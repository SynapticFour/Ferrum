"""The storage and failure test: every way of storing data, and failures.

Used through `workflow-check run <spec> --proof`. Three parts:

  a  the workflow of the spec 20 times: input as a file, registered only, stored as
     plaintext, stored as Crypt4GH; each on local disk and S3, each without and with HELIOS.
     Registered and plaintext also as a hard link into the run (Ferrum's ADR-048)
  b  registered data at size: one very large file, very many files, a workflow on 20 GB
  c  failures: each has to end in a clear error and never in a result
  d  WDL over TES: Ferrum hands the run to its own Docker TES, which starts Cromwell. Needs a
     gateway built with tes-docker. Asks whether what service-info promises there is true

A case that does not do what it should is reported as FAIL, also if it is a known gap.
"""
from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import random
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

# The S3 server that Ferrum names as its reference (docs/TESTED-S3-BACKENDS.md). MinIO's image is gone.
S3_IMAGE = "chrislusf/seaweedfs:3.80@sha256:1055999e08eed1789b0ae45d235126e4495e23d3fb9d6396293fd42539b1ae6a"
# Ferrum up to v0.5.20 names a Cromwell that cannot start a container (SynapticFour/Ferrum#385).
CROMWELL = "broadinstitute/cromwell:91"
DOCKER_CLIENT = "29.10.1"  # download.docker.com publishes checksums for current releases only
WDL = [Path(__file__).with_name(n) for n in ("look.wdl", "two.wdl", "hello.wdl")]
KINDS = ["file", "registered only", "plaintext", "Crypt4GH"]
ERRORS = {"EXECUTOR_ERROR", "SYSTEM_ERROR", "CANCELED"}
Row = Tuple[str, str, str, bool]  # case, what has to happen, what happened, ok

wc: Any = None  # the workflow-check script itself, set by run()


def ask(method: str, url: str, body: Any = None, token: Optional[str] = None, timeout: int = 120) -> Tuple[int, Any]:
    """Like wc.http, but an error answer is a result here and not the end."""
    headers = {"Content-Type": "application/json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, method=method, headers=headers,
                                 data=json.dumps(body).encode() if body is not None else None)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(req, timeout=timeout) as r:
            code, raw = r.status, r.read()
    except urllib.error.HTTPError as e:
        code, raw = e.code, e.read()
    try:
        return code, json.loads(raw or b"null")
    except ValueError:
        return code, raw.decode(errors="replace")


def short(x: Any, n: int = 160) -> str:
    text = x if isinstance(x, str) else json.dumps(x)
    text = re.sub(r"input_token=[^\s\"'&]+", "input_token=…", re.sub(r"\s+", " ", text))
    return text[:n].replace("|", "/")


class S3:
    """A throwaway S3 server on loopback, in Docker or from the program given with --s3-bin."""

    def __init__(self, run: Path, binary: Optional[str]) -> None:
        self.key, self.secret, self.bucket = "s4check", secrets.token_hex(20), "ferrum"
        self.dir, self.binary, self.name, self.proc = run / "s3", binary, "", None
        self.dir.mkdir()
        (self.dir / "data").mkdir()
        self.config = self.dir / "s3.json"
        self.config.write_text(json.dumps({"identities": [{
            "name": "check", "credentials": [{"accessKey": self.key, "secretKey": self.secret}],
            "actions": ["Admin", "Read", "List", "Tagging", "Write"]}]}))

    def __enter__(self) -> "S3":
        port = wc.free_port()
        self.url = f"http://127.0.0.1:{port}"
        args = ["server", "-dir=/data", "-s3", "-s3.port=8333", "-s3.config=/s3.json", "-ip.bind=0.0.0.0",
                "-master.volumeSizeLimitMB=1024"]
        if self.binary:
            args = ["server", f"-dir={self.dir / 'data'}", "-ip=127.0.0.1", "-ip.bind=127.0.0.1", "-s3",
                    f"-s3.port={port}", f"-s3.port.grpc={wc.free_port()}", f"-s3.config={self.config}", "-master.volumeSizeLimitMB=1024"]
            with open(self.dir / "s3.log", "wb") as log:
                self.proc = subprocess.Popen([self.binary, *args], cwd=self.dir, stdout=log, stderr=log)
        else:
            self.name = f"s4-workflow-check-s3-{port}"
            wc.sh(["docker", "run", "-d", "--rm", "--name", self.name, "-p", f"127.0.0.1:{port}:8333",
                   "-v", f"{self.config}:/s3.json:ro", S3_IMAGE, *args])
        for _ in range(60):
            if self.call("PUT", "", ok_only=False).returncode == 0:
                self.put("ready", b"yes")
                if self.get("ready") == b"yes":
                    return self
            time.sleep(1)
        self.__exit__()
        wc.die(f"the S3 server did not start, see {self.dir}")
        return self

    def __exit__(self, *_: Any) -> None:
        if self.proc:
            wc.stop(self.proc)
        if self.name:
            subprocess.run(["docker", "rm", "-f", self.name], capture_output=True)

    def call(self, method: str, key: str, *args: str, body: Optional[bytes] = None, ok_only: bool = True) -> Any:
        # The secret goes through curl's config on a file descriptor, not into the process list.
        conf = self.dir / "curl.conf"
        conf.write_text(f'user = "{self.key}:{self.secret}"\n')
        conf.chmod(0o600)
        if body is not None:
            (self.dir / "body").write_bytes(body)
            args = (*args, "-T", str(self.dir / "body"))
        got = subprocess.run(["curl", "-fsS", "--noproxy", "127.0.0.1", "-K", str(conf), "--aws-sigv4", "aws:amz:us-east-1:s3",
                              *(["-X", method] if method != "HEAD" else ["-I"]), *args, f"{self.url}/{self.bucket}/{key}"],
                             capture_output=True)
        if ok_only and got.returncode:
            wc.die(f"S3 {method} {key}: {got.stderr.decode(errors='replace')[:300]}")
        return got

    def get(self, key: str) -> bytes:
        return self.call("GET", key).stdout

    def put(self, key: str, data: bytes) -> None:
        self.call("PUT", key, body=data)

    def env(self) -> Dict[str, str]:
        return {"FERRUM_STORAGE__BACKEND": "s3", "FERRUM_STORAGE__S3_ENDPOINT": self.url,
                "FERRUM_STORAGE__S3_REGION": "us-east-1", "FERRUM_STORAGE__S3_BUCKET": self.bucket,
                "FERRUM_STORAGE__S3_ACCESS_KEY_ID": self.key, "FERRUM_STORAGE__S3_SECRET_ACCESS_KEY": self.secret}


class Node:
    """One Ferrum with its own folder, key and database, which can be stopped and started again."""

    def __init__(self, name: str, spec: Any, run: Path, binary: Path, ip: str, pg: Any,
                 s3: Optional[S3] = None, extra: Optional[Dict[str, str]] = None, links: bool = False,
                 before: Optional[Callable[[Any], Dict[str, str]]] = None) -> None:
        self.name, self.spec, self.binary, self.pg, self.s3, self.links = name, spec, binary, pg, s3, links
        self.root = run / ("ferrum-" + re.sub(r"\W+", "-", name.lower()))
        self.root.mkdir()
        for d in ("wes", "storage", "keys", "customer", "wdl"):
            (self.root / d).mkdir()
        # A customer's own folder, outside Ferrum: only a link inside its storage folder.
        (self.root / "storage" / "customer").symlink_to(self.root / "customer")
        for f in WDL:
            shutil.copy(f, self.root / "wdl" / f.name)
        self.host = f"{ip}:{wc.free_port(ip)}"
        self.db = pg.new("check_" + re.sub(r"\W+", "_", name.lower()))
        self.env = {**wc.gateway_env(spec, self.root, self.host, pg.url_of(self.db)),
                    "FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR": str(self.root / "keys"), **(extra or {})}
        if links:  # ADR-048: the engine gets a hard link to the stored file instead of a URL
            config = self.root / "ferrum.toml"
            config.write_text("[drs]\nworkflow_input_local_roots = "
                              + json.dumps([str(self.root / "storage"), str(self.root / "customer")]) + "\n")
            self.env["FERRUM_CONFIG"] = str(config)
        self.env["FERRUM_WES_ALLOWED_WORKFLOW_SOURCES"] += f",file://{self.root / 'wdl'}/"
        if s3:
            self.env.update(s3.env())
        if before:  # settings that need this node's own address and folder
            self.env.update(before(self))
        self.backend = "s3" if s3 else "local"
        self.proc: Any = None
        self.start()

    def start(self) -> None:
        self.proc = wc.start_gateway(self.binary, self.root, self.env, self.host)
        self.gw = wc.Gateway(f"http://{self.host}", self.host, self.proc.pid, self.root / "wes", self.root / "gateway.log")

    def stop(self) -> None:
        wc.stop(self.proc)

    def kill(self) -> None:
        self.proc.send_signal(signal.SIGKILL)
        self.proc.wait()

    # where the bytes are ---------------------------------------------------

    def at_rest(self, key: str) -> bytes:
        return self.s3.get(key) if self.s3 else (self.root / "storage" / key).read_bytes()

    def write(self, key: str, data: bytes) -> None:
        if self.s3:
            self.s3.put(key, data)
        else:
            path = self.root / "storage" / key
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def delete(self, key: str) -> None:
        if self.s3:
            self.s3.call("DELETE", key)
        else:
            (self.root / "storage" / key).unlink()

    # Ferrum ----------------------------------------------------------------

    def register(self, key: str, size: int, name: str, sha: Optional[str] = None, token: Optional[str] = None) -> str:
        item: Dict[str, Any] = {"kind": "existing_object", "storage_backend": self.backend, "storage_key": key,
                                "size": size, "name": name}
        if sha:
            item["checksums"] = [{"type": "sha-256", "checksum": sha}]
        code, got = ask("POST", f"{self.gw.base}/api/v1/ingest/register", {"items": [item]}, token)
        if code != 200:
            wc.die(f"register {name}: {code} {short(got)}")
        return got["result"]["object_ids"][0]

    def store(self, path: Path, kind: str, sha: Optional[str] = None) -> Tuple[str, str]:
        """Put a file into this Ferrum in one of the ways of KINDS[1:]. Returns object id and storage key."""
        if kind == "registered only":
            key = f"customer/{secrets.token_hex(4)}-{path.name}"
            self.write(key, path.read_bytes())
            oid = self.register(key, path.stat().st_size, path.name, sha)
        else:
            got = json.loads(wc.curl(self.gw, "-F", f"file=@{path}", "-F", f"encrypt={str(kind == 'Crypt4GH').lower()}",
                                     f"{self.gw.base}/api/v1/drs/ingest/file"))
            oid, key = got["id"], f"drs/{got['id']}"
            if (self.at_rest(key)[:8] == b"crypt4gh") != (kind == "Crypt4GH"):
                wc.die(f"{path.name} is not stored as {kind}")
        return oid, key

    def uri(self, oid: str) -> str:
        return f"drs://{self.host}/{oid}"

    def read(self, oid: str, *args: str, query: str = "", token: Optional[str] = None) -> Tuple[int, int, str]:
        """HTTP status, curl's exit code (0 = complete) and the hash of what arrived."""
        back = self.root / "back"
        back.write_bytes(b"")
        header = self.root / "header"
        header.write_text(f"Authorization: Bearer {token}\n" if token else "")
        got = subprocess.run(["curl", "-sS", "--noproxy", self.host.split(":")[0], "-o", str(back), "-w", "%{http_code}",
                              "-H", f"@{header}", *args, f"{self.gw.base}/api/v1/drs/objects/{oid}/stream{query}"],
                             capture_output=True, text=True)
        return int(got.stdout or 0), got.returncode, wc.sha256(back)

    def submit(self, oid: str, wait: int = 0, token: Optional[str] = None) -> Tuple[int, Any]:
        return self.post("look.wdl", {"look_at.f": self.uri(oid), "look_at.wait": wait}, token)

    def post(self, workflow: str, params: Dict[str, Any], token: Optional[str] = None) -> Tuple[int, Any]:
        return ask("POST", f"{self.gw.base}/ga4gh/wes/v1/runs", {
            "workflow_type": "WDL", "workflow_type_version": "1.0",
            "workflow_url": f"file://{self.root / 'wdl' / workflow}", "workflow_params": params}, token)

    def linked(self, run_id: str) -> int:
        """How many inputs of a run are hard links to stored files."""
        return sum(f.is_file() and f.stat().st_nlink > 1 for f in (self.root / "wes" / run_id / "inputs").rglob("*"))

    def state(self, run_id: str) -> str:
        code, got = ask("GET", f"{self.gw.base}/ga4gh/wes/v1/runs/{run_id}/status")
        return got["state"] if code == 200 else f"status {code}"

    def wait(self, run_id: str, seconds: int) -> str:
        end, state = time.time() + seconds, ""
        while time.time() < end:
            state = self.state(run_id)
            if state in wc.DONE:
                break
            time.sleep(2)
        return state

    def outputs(self, run_id: str) -> Optional[Dict[str, Any]]:
        f = self.root / "wes" / run_id / "miniwdl" / "outputs.json"
        return json.loads(f.read_text()) if f.is_file() else None

    def look(self, oid: str, seconds: int = 600) -> Tuple[str, Optional[str], str]:
        """Run the small workflow on an object: state, the hash that it saw, last error."""
        code, got = self.submit(oid)
        if code != 200:
            return f"refused with status {code}", None, short(got)
        run_id = got["run_id"]
        state = self.wait(run_id, seconds)
        out = self.outputs(run_id)
        folder = self.root / "wes" / run_id / "miniwdl"
        log = folder / "workflow.log"
        text = log.read_text(errors="replace") if state != "COMPLETE" and log.is_file() else ""
        found = re.search(r'ERROR workflow .*?error: "(\w+)"(?:, message: "([^"]*)")?', text)
        return state, (out or {}).get("look_at.sha256"), short(" ".join(x for x in found.groups() if x)) if found else ""


# ── part a ───────────────────────────────────────────────────────────────────


def values(out: Path) -> Dict[str, Any]:
    """Everything the workflow reports, without the name of the run's own folder."""
    run_id = out.parent.name
    return json.loads((out / "outputs.json").read_text().replace(str(out), "RUN").replace(run_id, "RUN"))


def part_a(nodes: List[Node], spec: Any, run: Path, a: Any, binary: Path) -> Tuple[bool, List[str]]:
    rows, reported, sealed = [], {}, []
    for node in nodes:
        for kind in KINDS[1:3] if node.links else KINDS:
            for helios in (False, True):
                name = f"{node.name}, {kind}, {'with' if helios else 'without'} HELIOS"
                print(f"\n== {name}", flush=True)
                stored: Optional[Dict[str, str]] = None
                rest: Dict[str, str] = {}
                if kind != "file":
                    stored = {}
                    for f in spec.d.get("input", []):
                        path = spec.data / f["name"]
                        oid, key = node.store(path, kind)
                        wc.read_back(node.gw, oid, kind == "Crypt4GH", wc.sha256(path), node.root / "back")
                        stored[f["name"]] = node.uri(oid)
                        rest[node.uri(oid)] = hashlib.sha256(node.at_rest(key)).hexdigest()
                started = time.time()
                state, out = wc.run_ferrum(node.gw, spec, a, spec.params(stored))
                minutes = (time.time() - started) / 60
                bad = [r[0] for r in wc.compare(spec, out) if not r[3]] if state == "COMPLETE" else wc.failed_steps(out)
                if stored and state == "COMPLETE" and node.links:
                    if node.linked(out.parent.name) != len(stored):
                        bad.append("inputs were not hard links")
                elif stored and state == "COMPLETE":
                    wc.check_engine_urls(node.gw, out)
                if state == "COMPLETE":
                    reported[name] = values(out)
                proof = "—"
                if helios and state == "COMPLETE":
                    s = wc.seal(node.gw, spec, run, a, binary, name, stored, out, rest)
                    sealed.append(s)
                    wrong = [t for t, ok in s[3] if not ok]
                    proof = "FAILED: " + "; ".join(wrong) if wrong else f"{len(s[3])} checks ok"
                rows.append((node.name, kind, state, not bad and state == "COMPLETE", proof, minutes, bad))
    first = next(iter(reported.values()), {})
    differ = sorted({k for v in reported.values() for k in set(first) | set(v) if v.get(k) != first.get(k)})
    want = sum(4 if node.links else len(KINDS) * 2 for node in nodes)
    ok = len(reported) == want and not differ and all(r[3] and "FAILED" not in r[4] for r in rows)
    count = sum(v is not None for v in first.values())
    lines = ["", f"## Part A, {want} runs: {'PASS' if ok else 'FAIL'}", "",
             "| Storage | Input | State | Expected values | HELIOS | Minutes |", "|---|---|---|---|---|---|",
             *[f"| {n} | {k} | `{st}` | {'ok' if good else 'DIFFERENT: ' + ', '.join(bad)} | {p} | {m:.1f} |"
               for n, k, st, good, p, m, bad in rows], "",
             f"{count} reported values, compared between {len(reported)} finished runs: "
             + (f"different in {', '.join(f'`{k}`' for k in differ)}." if differ else "all the same.")]
    return ok, lines


# ── part b ───────────────────────────────────────────────────────────────────


def disk_use(folder: Path) -> int:
    """Bytes really taken up, every file once, links not followed."""
    seen, total = set(), 0
    for base, _, names in os.walk(folder):
        for n in names:
            st = os.lstat(os.path.join(base, n))
            if (st.st_dev, st.st_ino) not in seen:
                seen.add((st.st_dev, st.st_ino))
                total += st.st_blocks * 512
    return total


def ferrum_use(node: Node) -> int:
    """Without the customer's files. A hard link to one of them is no second copy."""
    return disk_use(node.root) - disk_use(node.root / "customer")


def part_b(node: Node, links: Node, a: Any) -> Tuple[bool, List[str]]:
    rows: List[Row] = []
    customer, gb = node.root / "customer", 1000**3

    print(f"\n== one file of {a.proof_gb} GB, registered", flush=True)
    size, tail = a.proof_gb * gb, os.urandom(1024**2)
    big = customer / "large.bam"
    with open(big, "wb") as f:  # sparse: full length, only the end has content
        f.truncate(size - len(tail))
        f.seek(0, 2)
        f.write(tail)
    before, t = ferrum_use(node), time.time()
    oid = node.register("customer/large.bam", size, big.name)
    took, grown = time.time() - t, ferrum_use(node) - before
    status, code, got = node.read(oid, "-H", f"Range: bytes={size - len(tail)}-{size - 1}")
    good = status == 206 and code == 0 and got == hashlib.sha256(tail).hexdigest()
    rows.append((f"One file of {a.proof_gb} GB (sparse, only the last MiB has content)",
                 "registered in under 1 s, no copy, its last MiB comes back right",
                 f"{took:.2f} s, Ferrum's folder grew by {grown / 1e6:.1f} MB, last MiB {'right' if good else f'WRONG (status {status})'}",
                 took < 1 and grown < 10e6 and good))
    big.unlink()

    print(f"\n== {a.proof_files} files of 1 kB, registered", flush=True)
    many, batch = customer / "many", 1000
    for i in range(0, a.proof_files, batch):
        d = many / f"{i // batch:05}"
        d.mkdir(parents=True)
        for j in range(i, min(i + batch, a.proof_files)):
            (d / f"{j}.txt").write_bytes(f"file {j} ".encode().ljust(1000, b"."))
    ids: Dict[int, str] = {}
    before, db, t = ferrum_use(node), node.pg.size(node.db), time.time()
    end = t + a.proof_minutes * 60

    def send(i: int) -> Optional[str]:
        if time.time() > end:
            return "out of time"
        part = range(i, min(i + batch, a.proof_files))
        status, got = ask("POST", f"{node.gw.base}/api/v1/ingest/register", {"items": [
            {"kind": "existing_object", "storage_backend": "local", "size": 1000, "name": f"{j}.txt",
             "storage_key": f"customer/many/{i // batch:05}/{j}.txt"} for j in part]}, timeout=900)
        if status != 200:
            return f"{status} {short(got)}"
        ids.update(zip(part, got["result"]["object_ids"]))
        if len(ids) // batch % 50 == 0:
            print(f"  {len(ids):>9} after {time.time() - t:.0f} s", flush=True)
        return None

    with ThreadPoolExecutor(8) as pool:
        wrong = [x for x in pool.map(send, range(0, a.proof_files, batch)) if x]
    took, grown, db = time.time() - t, ferrum_use(node) - before, node.pg.size(node.db) - db
    sample = random.Random(1).sample(sorted(ids), min(1000, len(ids)))
    bad = 0
    t = time.time()
    for j in sample:
        code, got = ask("GET", f"{node.gw.base}/api/v1/drs/objects/{ids[j]}/stream")
        bad += code != 200 or got != f"file {j} ".ljust(1000, ".")
    each = (time.time() - t) / max(1, len(sample)) * 1000
    rows.append((f"{a.proof_files:,} files of 1 kB", f"all registered, {len(sample)} random ones come back right",
                 f"{len(ids):,} in {took / 60:.1f} min ({len(ids) / took:,.0f} per second, 8 requests at a time), "
                 f"database grew by {db / 1e6:,.0f} MB, Ferrum's folder by {grown / 1e6:.1f} MB; "
                 f"{len(sample) - bad} of {len(sample)} right, {each:.1f} ms each" + (f"; first error: {wrong[0]}" if wrong else ""),
                 len(ids) == a.proof_files and not wrong and not bad))
    shutil.rmtree(many)

    for n in (node, links):
        rows.append(large_run(n, a.proof_run_gb))
    return report("Part B, registered data at size", rows)


def large_run(node: Node, size_gb: int) -> Row:
    how = "as a hard link" if node.links else "through its URL"
    print(f"\n== a workflow on a registered file of {size_gb} GB, {how}", flush=True)
    path, h, gb = node.root / "customer" / "reads.fastq", hashlib.sha256(), 1000**3
    with open(path, "wb") as f:
        for _ in range(size_gb * 125):
            block = os.urandom(8_000_000)
            h.update(block)
            f.write(block)
    size, before = path.stat().st_size, ferrum_use(node)
    oid, cpu, t = node.register("customer/reads.fastq", size, path.name), node.gw.cpu(), time.time()
    state, seen, why = node.look(oid, 3600)
    copied = ferrum_use(node) - before
    path.unlink()
    right = state == "COMPLETE" and seen == h.hexdigest()
    return (f"Workflow on a registered file of {size_gb} GB, {how}",
            "right result, nothing copied" if node.links else "right result. The copied bytes are only recorded",
            f"`{state}` after {(time.time() - t) / 60:.1f} min, hash {'right' if right else 'WRONG'}, "
            f"{copied / gb:.2f} GB copied for this run, {node.gw.cpu() - cpu:.0f} CPU s of Ferrum {why}",
            right and (not node.links or copied < 10e6))


# ── part c ───────────────────────────────────────────────────────────────────


def link_token(secret: str, oid: str, expires: int) -> str:
    """Ferrum's own link format (input_token.rs), to have one that is already too old."""
    b64: Callable[[bytes], str] = lambda x: base64.urlsafe_b64encode(x).rstrip(b"=").decode()
    payload = f"{oid}\ncheck\n{expires}".encode()
    return f"fwi1.{b64(payload)}.{b64(hmac.new(secret.encode(), payload, hashlib.sha256).digest())}"


def person(secret: str, sub: str, scope: str = "") -> str:
    """A sign-in token of this test's own identity provider."""
    b64: Callable[[bytes], str] = lambda x: base64.urlsafe_b64encode(x).rstrip(b"=").decode()
    now = int(time.time())
    head = b64(b'{"alg":"HS256","typ":"JWT"}') + "." + b64(json.dumps(
        {"sub": sub, "iss": "https://check.test", "iat": now, "exp": now + 3600, "scope": scope}).encode())
    return f"{head}.{b64(hmac.new(secret.encode(), head.encode(), hashlib.sha256).digest())}"


def part_c(nodes: List[Node], run: Path, make: Callable[..., Node]) -> Tuple[bool, List[str]]:
    rows: List[Row] = []
    sample = run / "sample.txt"
    sample.write_bytes(os.urandom(150_000).hex().encode())  # several Crypt4GH blocks
    data, want = sample.read_bytes(), wc.sha256(sample)

    def refused(case: str, node: Node, oid: str) -> None:
        """Reading has to fail, and the workflow has to fail without a result."""
        status, code, got = node.read(oid)
        silent = status < 400 and code == 0
        rows.append((f"{node.name}: {case}, read", "an error, or a transfer that breaks off",
                     f"status {status}" + (f", transfer broken (curl {code})" if code else "")
                     + (", complete answer without a warning, " + ("other content" if got != want else "the registered part")
                        if silent else ""), not silent))
        state, seen, why = node.look(oid)
        failed = seen is None and (state in ERRORS or state.startswith("refused"))
        rows.append((f"{node.name}: {case}, workflow", "ends with an error, no result",
                     f"`{state}`" + (", GAVE A RESULT" if seen else "") + (f". {why}" if why else ""), failed))

    for node in nodes:
        print(f"\n== failures, {node.name}", flush=True)
        for kind in KINDS[1:]:
            oid, key = node.store(sample, kind)
            state, seen, why = node.look(oid)
            rows.append((f"{node.name}: nothing wrong, {kind}", "right result, so that the errors below mean something",
                         f"`{state}`, hash {'right' if seen == want else 'WRONG'} {why}", state == "COMPLETE" and seen == want))
            if kind == "registered only":
                same = node.at_rest(key) == data
                rows.append((f"{node.name}: the registered file after the run", "unchanged",
                             "unchanged" if same else "CHANGED", same))

        # Two samples, one file name.
        twins = []
        for i in (1, 2):
            twin = run / f"sample-{i}" / "reads.fastq"
            twin.parent.mkdir(exist_ok=True)
            twin.write_bytes(f"sample {i}\n".encode() * 100)
            twins.append((wc.sha256(twin), node.uri(node.store(twin, "registered only")[0])))
        code, got = node.post("two.wdl", {"two.x": twins[0][1], "two.y": twins[1][1]})
        state = node.wait(got["run_id"], 600) if code == 200 else f"status {code}"
        seen = (node.outputs(got["run_id"]) or {}).get("two.sha256") if code == 200 else None
        right = seen == [t[0] for t in twins]
        rows.append((f"{node.name}: two files with the same name in one workflow", "each input is its own file",
                     f"`{state}`" + ("" if right else ", WRONG FILE" if seen else ", no result"), state == "COMPLETE" and right))

        oid, key = node.store(sample, "Crypt4GH")
        raw = bytearray(node.at_rest(key))
        raw[len(raw) // 2] ^= 1
        node.write(key, bytes(raw))
        refused("one bit of the Crypt4GH file changed", node, oid)

        oid, key = node.store(sample, "registered only")
        node.delete(key)
        refused("registered file deleted", node, oid)
        changes = [("is longer", data + b"more"), ("is shorter", data[:-1000]),
                   ("has other content, same length", bytes([data[0] ^ 1]) + data[1:])]
        for text, new in changes:
            for sha in (None, want):
                oid, key = node.store(sample, "registered only", sha)
                node.write(key, new)
                refused(f"registered file {text}{', checksum given' if sha else ''}", node, oid)

    # The keys last: afterwards this node cannot read its own files any more.
    for node in nodes:
        print(f"\n== wrong key, {node.name}", flush=True)
        oid, _ = node.store(sample, "Crypt4GH")
        other = next(n for n in nodes if n is not node)
        kept = {f.name: f.read_bytes() for f in (node.root / "keys").iterdir() if f.is_file()}
        node.stop()
        for f in (other.root / "keys").iterdir():
            if f.is_file():
                (node.root / "keys" / f.name).write_bytes(f.read_bytes())
        node.start()
        refused("key exchanged after storing", node, oid)
        node.stop()
        for name, content in kept.items():
            (node.root / "keys" / name).write_bytes(content)
        node.start()
        status, code, got = node.read(oid)
        rows.append((f"{node.name}: the right key is back", "the file can be read again", f"status {status}", got == want))

    node = nodes[0]
    print("\n== links", flush=True)
    oid, _ = node.store(sample, "Crypt4GH")
    another, _ = node.store(sample, "plaintext")
    secret, now = node.env["FERRUM_DRS__WORKFLOW_INPUT_SECRET"], int(time.time())
    for text, target, expires, sign, open_ in [
            ("valid link", oid, now + 600, secret, True), ("expired link", oid, now - 1, secret, False),
            ("link of another file", another, now + 600, secret, False),
            ("link signed with another secret", oid, now + 600, secrets.token_hex(32), False)]:
        status, code, got = node.read(oid, query=f"?input_token={link_token(sign, target, expires)}")
        ok = (status == 200 and got == want) if open_ else status == 403
        rows.append((f"{text}", "opens the file" if open_ else "status 403", f"status {status}", ok))

    for text, engine_too in (("Ferrum killed, the engine lives on", False), ("Ferrum and the engine killed", True)):
        print(f"\n== {text}", flush=True)
        code, got = node.submit(oid, wait=40)
        run_id = got["run_id"]
        note = node.root / "wes" / run_id / "state.json"
        for _ in range(60):
            started = list((node.root / "wes" / run_id).rglob("call-look/task.log"))
            if node.state(run_id) == "RUNNING" and note.is_file() and started:
                break
            time.sleep(1)
        pid = json.loads(note.read_text()).get("engine_pid") if note.is_file() else None
        node.kill()
        if engine_too and pid:
            try:
                os.kill(int(pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
        time.sleep(5)
        node.start()
        state = node.wait(run_id, 180)
        out = (node.outputs(run_id) or {}).get("look_at.sha256")
        right = state == "COMPLETE" and out == want and not engine_too
        later = ""
        if state == "RUNNING":  # does one more start help, now that the engine has finished?
            node.stop()
            node.start()
            time.sleep(10)
            later = f", after one more start `{node.state(run_id)}`"
        rows.append((f"{text}, then started again", "within 3 minutes an error" + ("" if engine_too else " or the right result"),
                     f"`{state}`{later}" + (f", engine process {'known' if pid else 'NOT KNOWN'}") + (", result file is there" if out else ""),
                     bool(pid) and (state in ERRORS or right)))
        state, seen, why = node.look(oid)
        rows.append(("the same run once more", "right result", f"`{state}` {why}", state == "COMPLETE" and seen == want))

    print("\n== rights", flush=True)
    secret = secrets.token_hex(32)
    closed = make("sign-in", extra={"FERRUM_AUTH__REQUIRE_AUTH": "true", "FERRUM_AUTH__JWT_SECRET": secret,
                                    "FERRUM_AUTH__ISSUER": "https://check.test",
                                    "FERRUM_AUTH__REQUIRE_PASSPORT_FOR_BYTES": "true"})
    try:
        owner, guest = person(secret, "owner", "ferrum:collector"), person(secret, "guest")
        closed.write("customer/shared.txt", data)
        free = closed.register("customer/shared.txt", len(data), "shared.txt", token=owner)
        bound = closed.register("customer/shared.txt", len(data), "bound.txt", token=owner)
        closed.pg.sql(closed.db, f"UPDATE drs_objects SET dataset_id = 'closed-study' WHERE id = '{bound}'")
        for text, target, token, open_ in [
                ("signed in, open file", free, guest, True), ("not signed in, open file", free, None, False),
                ("signed in, file of a closed study", bound, guest, False),
                ("not signed in, file of a closed study", bound, None, False)]:
            status, code, got = closed.read(target, token=token)
            ok = (status == 200 and got == want) if open_ else status in (401, 403)
            rows.append((f"{text}, read", "opens" if open_ else "status 401 or 403", f"status {status}", ok))
            code, answer = closed.submit(target, token=token)
            ok = code == 200 if open_ else code in (401, 403)
            rows.append((f"{text}, workflow", "accepted" if open_ else "refused with 401 or 403",
                         f"status {code}" + (f" {short(answer, 100)}" if code != 200 else ""), ok))
    finally:
        closed.stop()
    return report("Part C, failures", rows, [
        "The workflow here is one small step that reads its input completely. "
        "An expired link was tested on the link itself; a workflow that waits longer than 6 hours was not run. "
        "This build has no rules for closed studies, so it refuses them to everybody. That a person with the "
        "right permission gets in is therefore not shown."])


def report(title: str, rows: List[Row], notes: Optional[List[str]] = None) -> Tuple[bool, List[str]]:
    good = sum(r[3] for r in rows)
    for r in rows:
        print(f"  {'ok  ' if r[3] else 'FAIL'}  {r[0]}: {r[2]}")
    return good == len(rows), [
        "", f"## {title}: {'PASS' if good == len(rows) else 'FAIL'} ({good} of {len(rows)})", "",
        "| Case | Has to happen | Happened | |", "|---|---|---|---|",
        *[f"| {c} | {w} | {h.strip()} | {'ok' if ok else '**FAIL**'} |" for c, w, h, ok in rows],
        *[x for n in notes or [] for x in ("", n)]]


# ── part d ───────────────────────────────────────────────────────────────────


def docker_client(folder: Path) -> Path:
    """A static docker program for the Cromwell container, whose image has none. Checked by its SHA-256."""
    if os.environ.get("S4_DOCKER_CLIENT"):
        return Path(os.environ["S4_DOCKER_CLIENT"]).resolve()
    base, target = f"https://download.docker.com/linux/static/stable/x86_64/docker-{DOCKER_CLIENT}.tgz", folder / "docker.tgz"
    wc.sh(["curl", "-fsSL", "-o", str(target), base])
    want = re.search(r"\b[0-9a-f]{64}\b", wc.sh(["curl", "-fsSL", base + ".sha256"]))
    if not want or wc.sha256(target) != want[0]:
        wc.die("the docker program from download.docker.com has another checksum than published there")
    wc.sh(["tar", "-xzf", str(target), "-C", str(folder), "docker/docker"])
    return folder / "docker" / "docker"


def part_d(run: Path, ip: str, make: Callable[..., Node]) -> Tuple[bool, List[str]]:
    rows: List[Row] = []
    # The container fetches the workflow over HTTP; a file:// address means nothing in there.
    port = wc.free_port(ip)
    files = subprocess.Popen([sys.executable, "-m", "http.server", str(port), "--bind", ip, "--directory",
                              str(WDL[0].parent)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    source = f"http://{ip}:{port}/"

    def tes(name: str, **more: str) -> Node:
        node = make(name, before=lambda n: {
            "FERRUM_WES_EXECUTOR": "tes", "FERRUM_TES_BACKEND": "docker",
            "FERRUM_WES_TES_URL": f"http://{n.host}/ga4gh/tes/v1", "FERRUM_WES_GATEWAY_INTERNAL_URL": f"http://{n.host}",
            "FERRUM_TES_WORK_DIR": str(n.root / "tes"), "FERRUM_WES_TES_WORK_HOST_PREFIX": str(n.root / "wes"),
            "FERRUM_WES_TES_WDL_BASH_LAUNCH": "1", "FERRUM_TES_DOCKER_MOUNT_SOCKET": "1",
            "FERRUM_TES_DOCKER_CLI_HOST_PATH": str(client), "FERRUM_TES_DOCKER_CLI_CONTAINER_PATH": "/usr/local/bin/docker",
            "FERRUM_TES_DOCKER_NETWORK_MODE": "host", "FERRUM_WES_ALLOWED_WORKFLOW_SOURCES": source,
            "FERRUM_WES_TES_IMAGE_WDL": image, **more})
        return node

    def promised(node: Node) -> List[str]:
        return sorted(ask("GET", f"{node.gw.base}/ga4gh/wes/v1/service-info")[1]["workflow_type_versions"])

    def go(node: Node, workflow: str, params: Dict[str, Any]) -> Tuple[str, str]:
        """State, and everything the run left as text."""
        code, got = ask("POST", f"{node.gw.base}/ga4gh/wes/v1/runs", {
            "workflow_type": "WDL", "workflow_type_version": "1.0", "workflow_url": source + workflow, "workflow_params": params})
        if code != 200:
            return f"refused with status {code}", short(got, 400)
        state = node.wait(got["run_id"], 900)
        time.sleep(3)
        folder = node.root / "wes" / got["run_id"]
        return state, "\n".join(f.read_text(errors="replace") for f in (folder / "stdout.txt", folder / "stderr.txt") if f.is_file())

    def last(text: str) -> str:
        bad = [x for x in text.splitlines() if re.search(r"exception|error|refused|denied|not found", x, re.I)]
        return short(re.sub(r"\x1b\[[0-9;]*m", "", bad[-1]), 200) if bad else ""

    client = docker_client(run)
    image = os.environ.get("FERRUM_WES_TES_IMAGE_WDL", CROMWELL)
    nodes: List[Node] = []
    try:
        node = tes("WDL over TES")
        nodes.append(node)
        types = promised(node)
        rows.append(("What Ferrum promises when its TES answers", "WDL is in the list", ", ".join(types), "WDL" in types))
        # An empty value counts as not set, so this node uses the image that Ferrum names itself.
        own = tes("TES with Ferrums own Cromwell", FERRUM_WES_TES_IMAGE_WDL="")
        nodes.append(own)
        state, text = go(own, "hello.wdl", {"hello.name": "Stuttgart"})
        rows.append(("A WDL with the Cromwell image that Ferrum names itself", "COMPLETE",
                     f"{state} {last(text) if state != 'COMPLETE' else ''}", state == "COMPLETE" and "hello Stuttgart" in text))
        own.stop()
        data = os.urandom(300_000)
        sample = run / "tes-sample.bin"
        sample.write_bytes(data)
        want = hashlib.sha256(data).hexdigest()
        state, text = go(node, "hello.wdl", {"hello.name": "Stuttgart"})
        rows.append(("A WDL without input files", "COMPLETE, and the container's own answer in the result",
                     f"{state} {last(text) if state != 'COMPLETE' else ''}", state == "COMPLETE" and "hello Stuttgart" in text))
        for kind in ("plaintext", "Crypt4GH"):
            oid, _ = node.store(sample, kind)
            state, text = go(node, "look.wdl", {"look_at.f": node.uri(oid)})
            seen = want in text
            rows.append((f"A WDL with a file from DRS, {kind}", "COMPLETE, and the workflow saw the original bytes",
                         f"{state}, {'right' if seen else 'no right'} hash {last(text) if not seen else ''}", state == "COMPLETE" and seen))
        state, text = go(node, "hello.wdl", {"hello.name": "x", "hello.code": 3})
        rows.append(("A step that fails", "an error state, no result", state, state in ERRORS))
        # As on a public node: only some images may run, and Cromwell is not one of them.
        shut = tes("TES without the engine image", FERRUM_TES_ALLOWED_IMAGES="ubuntu:24.04")
        nodes.append(shut)
        types = promised(shut)
        state, text = go(shut, "hello.wdl", {"hello.name": "x"})
        rows.append(("The engine's image is not on the list of allowed images: the run", "refused or an error, never COMPLETE",
                     f"{state} {last(text)}", state != "COMPLETE" and not state.startswith("status")))
        rows.append(("The same node: what Ferrum promises", "WDL is not in the list", ", ".join(types) or "nothing", "WDL" not in types))
    finally:
        files.terminate()
        for n in nodes:
            n.stop()
    return report("Part D: WDL over TES", rows, [
f"All other cases use `{image}`.",
        "Ferrum starts one container with Cromwell, and Cromwell starts the steps beside it. That needs the Docker socket "
        "inside the Cromwell container, which gives a workflow full control of the machine. Not for a public node."])


# ── all of it ────────────────────────────────────────────────────────────────


def run(script: Any, spec: Any, a: Any, binary: Path, folder: Path) -> Tuple[bool, List[str]]:
    global wc
    wc = script
    results: List[Tuple[bool, List[str]]] = []
    ip = a.bind or wc.container_host()
    nodes: List[Node] = []
    with wc.Postgres(a.database_url) as _, S3(folder, a.s3_bin) as s3:
        pg = wc.Postgres.current

        def make(name: str, **kw: Any) -> Node:
            return Node(name, spec, folder, binary, ip, pg, **kw)

        try:
            if set(a.proof) & set("abc"):
                nodes.append(make("local disk"))
                nodes.append(make("S3", s3=s3))
                nodes.append(make("local disk with hard links", links=True))
            if "a" in a.proof:
                results.append(part_a(nodes, spec, folder, a, binary))
            if "c" in a.proof:
                results.append(part_c(nodes, folder, make))
            if "b" in a.proof:
                results.append(part_b(nodes[0], nodes[2], a))
            if "d" in a.proof:
                results.append(part_d(folder, ip, make))
        finally:
            for n in nodes:
                n.stop()
                for d in ("storage", "keys", "customer"):  # copies of public data and throwaway keys
                    shutil.rmtree(n.root / d, ignore_errors=True)
    shutil.rmtree(folder / "s3", ignore_errors=True)
    lines = ["", "S3 server: " + (f"`{Path(a.s3_bin).name}` given with --s3-bin" if a.s3_bin else f"`{S3_IMAGE.split('@')[0]}`")
             + ". Each storage has its own Ferrum, database and key."]
    return all(ok for ok, _ in results), lines + [x for _, part in results for x in part]
