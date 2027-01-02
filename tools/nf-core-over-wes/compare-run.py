#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run a Nextflow pipeline twice, by itself and through Ferrum's WES, and compare the results.

By itself it reads the sample files from their addresses. Through Ferrum every sample file is stored
first, encrypted, and the sample table names `drs://` in its place. The pipeline is not changed.

    compare-run.py --pipeline URL --revision TAG --profile test,docker --table CSV-ADDRESS \\
        --same '*.consensus.fa' --same variants_long_table.csv --out DIR

--same: results that have to exist and be equal byte by byte. All other files are only counted: many
contain a date, a path or a random order. --same-records: the same for VCF files, without their header,
which names the command and the time. --plain runs it a third time, with the sample files stored
without encryption, to see what the encryption costs. Exit 0 if every run through Ferrum completed,
wrote files of the same names, the named results are equal, and Ferrum's origin graph names every
sample file.

FERRUM_URL: address of the gateway (default http://127.0.0.1:8080), which has to run on this machine
with FERRUM_WES_EXECUTOR=local. Nextflow has to be on the PATH.
"""

import argparse
import csv
import gzip
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

BASE = os.environ.get("FERRUM_URL", "http://127.0.0.1:8080").rstrip("/")
END = {"COMPLETE", "EXECUTOR_ERROR", "SYSTEM_ERROR", "CANCELED", "PREEMPTED"}


def pieces(parts):
    for part in parts:
        if isinstance(part, Path):
            with open(part, "rb") as f:
                while block := f.read(1 << 20):
                    yield block
        else:
            yield part


def public_address(cell):
    """Public S3 buckets answer over https as well, without an account."""
    if cell.startswith("s3://"):
        bucket, key = cell[5:].split("/", 1)
        return f"https://{bucket}.s3.amazonaws.com/{key}"
    return cell


def ask(path, form=None):
    """GET, or POST of a multipart form: name -> text, (file name, bytes), or (file name, path)."""
    request = urllib.request.Request(BASE + path)
    if form is not None:
        edge, parts = uuid.uuid4().hex, []
        for name, value in form.items():
            file, content = value if isinstance(value, tuple) else (None, value.encode())
            head = f'--{edge}\r\nContent-Disposition: form-data; name="{name.strip()}"'
            parts += [(head + (f'; filename="{file}"' if file else "") + "\r\n\r\n").encode(), content, b"\r\n"]
        parts.append(f"--{edge}--\r\n".encode())
        # Piece by piece: a sample file can be larger than the memory.
        request.data = pieces(parts)
        request.add_header("Content-Length", str(sum(p.stat().st_size if isinstance(p, Path) else len(p) for p in parts)))
        request.add_header("Content-Type", f"multipart/form-data; boundary={edge}")
    try:
        with urllib.request.urlopen(request, timeout=7200) as answer:
            return json.load(answer)
    except urllib.error.HTTPError as e:
        sys.exit(f"{path} answered {e.code}: {e.read()[:800].decode(errors='replace')}")


def store_samples(table, encrypt):
    """Every address in the table becomes an object in Ferrum. Returns the new table and the ids."""
    ids = {}
    rows = list(csv.reader(io.StringIO(table)))
    for row in rows[1:]:
        for i, cell in enumerate(row):
            if "://" not in cell:
                continue
            if cell not in ids:
                name = cell.rsplit("/", 1)[-1]
                with tempfile.TemporaryDirectory() as d:
                    content = Path(d) / "content"
                    with urllib.request.urlopen(public_address(cell), timeout=900) as r, open(content, "wb") as f:
                        shutil.copyfileobj(r, f, 1 << 20)
                    begin, size = time.time(), content.stat().st_size
                    made = ask("/api/v1/drs/ingest/file", {"encrypt": str(encrypt).lower(), "file": (name, content)})
                ids[cell] = made["id"]
                print(f"stored {name}, {size} bytes, in {time.time() - begin:.0f} s, as {made['id']}", flush=True)
            row[i] = ask(f"/ga4gh/drs/v1/objects/{ids[cell]}")["self_uri"]
    out = io.StringIO()
    csv.writer(out, lineterminator="\n").writerows(rows)
    return out.getvalue(), sorted(ids.values())


def through_ferrum(a, table, encrypt=True):
    given, ids = store_samples(table, encrypt)
    begin = time.time()
    extra = {} if not a.attach else {"workflow_attachment ": (a.attach.name, a.attach)}  # a second part of the same name
    run = ask("/ga4gh/wes/v1/runs", {
        "workflow_type": "Nextflow",
        "workflow_type_version": "DSL2",
        "workflow_url": a.pipeline,
        "workflow_engine_parameters": json.dumps({"profile": a.profile, **({"revision": a.revision} if a.revision else {})}),
        "workflow_params": json.dumps({"input": "samples.csv", "outdir": "results", **a.params}),
        "workflow_attachment": ("samples.csv", given.encode()),
        **extra,
    })["run_id"]
    print(f"Ferrum run {run}", flush=True)
    while (state := ask(f"/ga4gh/wes/v1/runs/{run}/status")["state"]) not in END:
        time.sleep(10)
    graph = ask(f"/api/v1/wes/runs/{run}/provenance")["graph"]
    named = {n["id"] for n in graph["nodes"] if n["type"] == "drs_object"}
    return run, state, sorted(set(ids) - named), len(ids), time.time() - begin


def alone(a, table, folder):
    folder.mkdir(parents=True)
    (folder / "samples.csv").write_text(table)
    if a.attach:
        shutil.copy(a.attach, folder)
    (folder / "params.json").write_text(json.dumps(a.params))
    with open(folder / "nextflow.txt", "w") as log:
        code = subprocess.run(
            ["nextflow", "run", a.pipeline, *(["-r", a.revision] if a.revision else []), "-profile", a.profile,
             "-params-file", "params.json", "--input", "samples.csv", "--outdir", "results"],
            cwd=folder, stdout=log, stderr=subprocess.STDOUT).returncode
    return code


def files(folder):
    return {p.relative_to(folder).as_posix(): p for p in folder.rglob("*")
            if p.is_file() and "pipeline_info" not in p.relative_to(folder).parts}


def sha(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def records(path):
    """The lines of a VCF file without its header."""
    digest = hashlib.sha256()
    with (gzip.open if path.suffix == ".gz" else open)(path, "rb") as f:
        for line in f:
            if not line.startswith(b"#"):
                digest.update(line)
    return digest.hexdigest()


def compare(a, one, two, missing):
    """Two result folders. Returns the files equal in both, the files in both, and what is wrong."""
    both = sorted(one.keys() & two.keys())
    equal = {n for n in both if sha(one[n]) == sha(two[n])}
    bad = [f"only in one: {n}" for n in sorted(one.keys() ^ two.keys())]
    bad += [f"not in the origin graph: {i}" for i in missing]
    lines = ["| Result | Files | Equal |", "|---|---|---|"]
    for pattern, same in [(p, lambda n: n in equal) for p in a.same] + [
            (p, lambda n: records(one[n]) == records(two[n])) for p in a.same_records]:
        found = [n for n in both if Path(n).match(pattern)]
        good = [n for n in found if same(n)]
        lines.append(f"| `{pattern}` | {len(found)} | {len(good)} |")
        if not found:
            bad.append(f"no result is called {pattern}")
        bad += [f"different: {n}" for n in found if n not in good]
    lines += [f"| all files | {len(both)} | {len(equal)} |", ""]
    return lines, [n for n in both if n not in equal], bad


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("pipeline", "revision", "profile", "table", "out"):
        ap.add_argument(f"--{name}", required=name != "revision", default="")
    ap.add_argument("--same", action="append", default=[])
    ap.add_argument("--same-records", action="append", default=[])
    ap.add_argument("--params", type=json.loads, default={}, help="more parameters of the pipeline, as JSON")
    ap.add_argument("--attach", type=Path, help="a file the parameters name, such as target regions")
    ap.add_argument("--plain", action="store_true", help="a third run, with the samples stored unencrypted")
    ap.add_argument("--runs-dir", required=True, help="Ferrum's FERRUM_WES_WORK_DIR")
    a = ap.parse_args()
    out = Path(a.out).resolve()
    with urllib.request.urlopen(a.table, timeout=60) as r:
        table = r.read().decode()

    through = []
    for encrypt in [True] + [False] * a.plain:
        run, state, missing, samples, seconds = through_ferrum(a, table, encrypt)
        folder = Path(a.runs_dir) / run
        if state != "COMPLETE":
            for name in ("stdout.txt", "stderr.txt"):
                print(f"== {name}\n" + "\n".join((folder / name).read_text(errors="replace").splitlines()[-60:]))
            sys.exit(f"the run through Ferrum ended as {state}")
        print(f"finished after {seconds / 60:.0f} min", flush=True)
        through.append(("with Crypt4GH" if encrypt else "without encryption", folder / "results", missing, seconds))
        if encrypt:
            (out / "run-id.txt").write_text(run + "\n")
    begin = time.time()
    if alone(a, table, out / "alone"):
        print((out / "alone/nextflow.txt").read_text(errors="replace")[-4000:])
        sys.exit("Nextflow alone failed, so there is nothing to compare")
    seconds = time.time() - begin

    bad = []
    lines = [f"# {a.pipeline} {a.revision}", "",
             f"{samples} sample files stored in Ferrum and named as `drs://` in the sample table. "
             "The pipeline is unchanged. Each run is compared with Nextflow alone.", "",
             "| Run | Minutes |", "|---|---|",
             *[f"| Ferrum, samples stored {how} | {s / 60:.0f} |" for how, _, _, s in through],
             f"| Nextflow alone, last | {seconds / 60:.0f} |", "",
             "The first run also downloads the containers.", ""]
    for how, results, missing, _ in through:
        table_lines, others, wrong = compare(a, files(out / "alone/results"), files(results), missing)
        lines += [f"## Samples stored {how}", "", *table_lines,
                  "Different, for example because of a date, a path or a random order:", "", *[f"- `{n}`" for n in others[:40]]]
        if len(others) > 40:
            lines.append(f"- and {len(others) - 40} more")
        lines.append("")
        bad += [f"{how}: {w}" for w in wrong]
    lines += [*[f"- **{b}**" for b in bad], "", "RESULT: " + ("FAIL" if bad else "PASS")]
    (out / "RESULT.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
