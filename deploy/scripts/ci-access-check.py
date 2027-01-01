#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Who may read and change what, asked at a running node with sign-in on.

Starts the gateway on an empty PostgreSQL database and plays three people: a stranger without
a token, Bob who is only signed in, and Alice who may upload. Every case here was possible
once and should not have been, or has to keep working for the owner.

    ci-access-check.py <ferrum-gateway> <postgres-url of an EMPTY database>
"""
import base64, hashlib, hmac, json, os, signal, subprocess, sys, tempfile, time
import urllib.error, urllib.request

GATEWAY, PG_URL = os.path.abspath(sys.argv[1]), sys.argv[2]
SECRET = base64.b16encode(os.urandom(24)).decode()
PORT = 18099
BASE = f"http://127.0.0.1:{PORT}"
failures = []


def token(sub, **claims):
    def enc(part):
        return base64.urlsafe_b64encode(json.dumps(part).encode()).rstrip(b"=").decode()

    now = int(time.time())
    body = enc({"alg": "HS256", "typ": "JWT"}) + "." + enc(
        {"sub": sub, "iat": now, "exp": now + 3600, **claims}
    )
    sig = hmac.new(SECRET.encode(), body.encode(), hashlib.sha256).digest()
    return body + "." + base64.urlsafe_b64encode(sig).rstrip(b"=").decode()


def call(who, method, path, body=None, raw=None, content_type="application/json"):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    req = urllib.request.Request(BASE + path, method=method, data=data)
    if data is not None:
        req.add_header("Content-Type", content_type)
    if who:
        req.add_header("Authorization", "Bearer " + who)
    try:
        with urllib.request.urlopen(req, timeout=30) as res:
            return res.status, res.read()
    except urllib.error.HTTPError as err:
        return err.code, err.read()


def expect(what, got, *wanted):
    ok = got in wanted
    print(("ok    " if ok else "FAIL  ") + f"{what}: {got}")
    if not ok:
        failures.append(f"{what}: got {got}, wanted {' or '.join(map(str, wanted))}")


def upload(who, name, content):
    form = (
        b'--X\r\nContent-Disposition: form-data; name="file"; filename="' + name.encode()
        + b'"\r\n\r\n' + content + b"\r\n--X--\r\n"
    )
    status, body = call(
        who, "POST", "/api/v1/drs/ingest/file", raw=form, content_type="multipart/form-data; boundary=X"
    )
    return status, (json.loads(body)["id"] if status == 200 else None)


work = tempfile.mkdtemp(prefix="ferrum-access-")
objects = os.path.join(work, "objects")
os.makedirs(objects)
with open(os.path.join(work, "config.toml"), "w") as f:
    f.write(
        f'bind = "127.0.0.1:{PORT}"\n[auth]\nrequire_auth = true\njwt_secret = "{SECRET}"\n'
        f'[database]\ndriver = "postgres"\nurl = "{PG_URL}"\nrun_migrations = true\n'
        f'[storage]\nbackend = "local"\nbase_path = "{objects}"\n'
    )
env = {k: v for k, v in os.environ.items() if not k.startswith("FERRUM_")}
env.update(HOME=work, FERRUM_CONFIG=os.path.join(work, "config.toml"), FERRUM_PUBLIC_BASE_URL=BASE)
log = open(os.path.join(work, "gateway.log"), "w")
gateway = subprocess.Popen([GATEWAY], cwd=work, env=env, stdout=log, stderr=log)
try:
    for _ in range(120):
        try:
            if call(None, "GET", "/health")[0] == 200:
                break
        except OSError:
            pass
        if gateway.poll() is not None:
            sys.exit("the gateway stopped:\n" + open(log.name).read()[-3000:])
        time.sleep(0.5)

    stranger, bob = None, token("bob")
    alice = token("alice", scope="ferrum:collector")
    admin = token("root", scope="ferrum:admin")

    print("== a stranger sees nothing on a new node")
    status, secret = upload(alice, "Mustermann.fasta", b">c\nACGT\n")
    expect("Alice uploads", status, 200)
    expect("a stranger uploads", upload(stranger, "x.fasta", b">c\nA\n")[0], 401)
    for path in (
        "/api/v1/drs/objects",
        f"/ga4gh/drs/v1/objects/{secret}",
        f"/api/v1/drs/objects/{secret}/stream",
        f"/api/v1/drs/objects/{secret}/provenance",
        f"/api/v1/wes/provenance/graph?root_id={secret}&root_type=drs_object",
        "/api/v1/ingest/jobs",
        "/ga4gh/tes/v1/tasks",
        "/ga4gh/wes/v1/runs",
        "/api/v1/audit/residency",
        "/admin/security/events",
    ):
        expect(f"stranger GET {path.replace(secret, '<id>')}", call(stranger, "GET", path)[0], 401)

    print("== a Beacon dataset answers only whom its level names")
    with open(os.path.join(os.path.dirname(__file__), "../../profiles/edge/fixtures/edge-variants.vcf.gz"), "rb") as f:
        expect("Alice uploads a VCF", upload(alice, "cohort.vcf.gz", f.read())[0], 200)
    ask = "/ga4gh/beacon/v2/g_variants?referenceName=chr1&start=1000&referenceBases=A&alternateBases=T"
    for _ in range(40):
        if b'"default"' in call(admin, "GET", "/api/v1/beacon/datasets")[1]:
            break
        time.sleep(0.25)
    for level, for_stranger, for_bob in (
        (None, 401, 403),
        ("controlled", 401, 403),
        ("registered", 401, 200),
        ("public", 200, 200),
    ):
        if level:
            call(admin, "PUT", "/api/v1/beacon/datasets/default/access", {"access_level": level})
        expect(f"stranger asks a {level or 'new'} dataset", call(stranger, "GET", ask)[0], for_stranger)
        expect(f"Bob asks a {level or 'new'} dataset", call(bob, "GET", ask)[0], for_bob)
        expect(f"an administrator asks a {level or 'new'} dataset", call(admin, "GET", ask)[0], 200)

    print("== being signed in does not make other people's files yours")
    entry = f"/api/v1/drs/objects/{secret}"
    expect("Bob changes Alice's file", call(bob, "PUT", entry, {"name": "x"})[0], 403)
    expect("Bob deletes Alice's file", call(bob, "DELETE", entry)[0], 403)
    workspaces = {}
    for name, who in (("alice", alice), ("bob", bob)):
        status, body = call(who, "POST", "/workspaces/v1/workspaces", {"name": name, "slug": name})
        expect(f"{name} creates a workspace", status, 200, 201)
        workspaces[name] = json.loads(body)["id"]
    link = "/workspaces/v1/workspaces/{}/objects/link"
    expect("Bob moves Alice's file to his workspace", call(bob, "POST", link.format(workspaces["bob"]), {"object_ids": [secret]})[0], 403)
    expect("Alice moves it to hers", call(alice, "POST", link.format(workspaces["alice"]), {"object_ids": [secret]})[0], 200)
    expect("Bob reads the private file", call(bob, "GET", entry + "/stream")[0], 403)
    expect("Bob moves the private file to his workspace", call(bob, "POST", link.format(workspaces["bob"]), {"object_ids": [secret]})[0], 403)
    expect("Alice still reads it", call(alice, "GET", entry + "/stream")[0], 200)

    print("== a second entry is no way around the first one's protection")
    os.makedirs(os.path.join(objects, ".crypt4gh-keys"), exist_ok=True)
    with open(os.path.join(objects, ".crypt4gh-keys", "node.sec"), "w") as f:
        f.write("not a real key")
    carol = token("carol", scope="ferrum:collector")
    for label, key, encrypted in (
        ("the private file", f"drs/{secret}", True),
        ("the node's secret key", ".crypt4gh-keys/node.sec", False),
    ):
        new = {"name": "mine.txt", "size": 9, "checksums": [], "storage_backend": "local",
               "storage_key": key, "is_encrypted": encrypted}
        expect(f"Bob registers {label}", call(bob, "POST", "/api/v1/drs/objects", new)[0], 403)
        expect(f"Carol, who may upload, registers {label}", call(carol, "POST", "/api/v1/drs/objects", new)[0], 400, 403)
        item = {"kind": "existing_object", "storage_backend": "local", "storage_key": key, "size": 9, "is_encrypted": encrypted}
        expect(f"Carol registers {label} in a batch", call(carol, "POST", "/api/v1/ingest/register", {"items": [item]})[0], 400, 403)
    with open(os.path.join(objects, "run7.bam"), "w") as f:
        f.write("abc")
    item = {"kind": "existing_object", "storage_backend": "local", "storage_key": "run7.bam", "size": 3}
    expect("Carol registers a file of the laboratory", call(carol, "POST", "/api/v1/ingest/register", {"items": [item]})[0], 200)

    print("== tasks belong to whoever submitted them")
    task = {"name": "t", "executors": [{"image": "alpine", "command": ["true"], "env": {"TOKEN": "hidden"}}]}
    status, body = call(alice, "POST", "/ga4gh/tes/v1/tasks", task)
    expect("Alice submits a task", status, 200)
    tid = json.loads(body)["id"]
    expect("Bob reads Alice's task", call(bob, "GET", f"/ga4gh/tes/v1/tasks/{tid}?view=FULL")[0], 404)
    expect("Bob cancels Alice's task", call(bob, "POST", f"/ga4gh/tes/v1/tasks/{tid}:cancel")[0], 404)
    expect("tasks in Bob's list", len(json.loads(call(bob, "GET", "/ga4gh/tes/v1/tasks")[1])["tasks"]), 0)
    expect("Alice reads her task", call(alice, "GET", f"/ga4gh/tes/v1/tasks/{tid}")[0], 200)
    expect("an administrator reads it", call(admin, "GET", f"/ga4gh/tes/v1/tasks/{tid}")[0], 200)

    print("== the list of reference genomes is for administrators to change")
    genome = {"id": "mine", "display_name": "x", "organism": "x", "population_scope": {"type": "global"}}
    for name, who, wanted in (("a stranger", stranger, 401), ("Bob", bob, 403), ("an administrator", admin, 201)):
        expect(f"{name} adds a genome", call(who, "POST", "/api/v1/references", genome)[0], wanted)

    print("== the owner keeps the right to change and delete")
    status, own = upload(bob, "mine.fasta", b">c\nAC\n")
    expect("Bob uploads", status, 200)
    expect("Bob renames his file", call(bob, "PUT", f"/api/v1/drs/objects/{own}", {"name": "n.fasta"})[0], 200)
    expect("Alice deletes Bob's file", call(alice, "DELETE", f"/api/v1/drs/objects/{own}")[0], 403)
    expect("Bob deletes his file", call(bob, "DELETE", f"/api/v1/drs/objects/{own}")[0], 200)
finally:
    gateway.send_signal(signal.SIGTERM)
    try:
        gateway.wait(20)
    except subprocess.TimeoutExpired:
        gateway.kill()

print()
if failures:
    print(f"{len(failures)} of the answers were wrong:")
    print("\n".join("  " + f for f in failures))
    sys.exit(1)
print("every answer as expected")
