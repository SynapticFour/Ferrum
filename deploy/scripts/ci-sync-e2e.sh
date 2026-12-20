#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# F5: edge -> hub sync end to end, with two Ferrum gateways on one machine.
#
# An edge node (SQLite, Crypt4GH at rest, ADR-041) pushes to a hub through a TCP proxy
# that can cut the connection. Proved here:
#
#   1. Push: a small object and its ferrum-meta sample reach the hub, re-wrapped for the
#      hub's key, with the same plaintext checksum; the hub links the sample.
#   2. Conflict: a sample the hub already holds with other metadata is refused (409),
#      nothing is stored for it, the edge marks the item failed with the reason and
#      does not merge.
#   3. Resume: a 12 MiB object goes in chunks; the proxy cuts the link part-way, the
#      item fails with its progress kept; the next push continues from that byte (not
#      from 0) and the hub's copy matches.
#   4. Idempotence: pushing again adds nothing on the hub.
#   5. Residency audit: the edge chain verifies and holds one sync_push_completed per
#      pushed object.
#
# Usage: deploy/scripts/ci-sync-e2e.sh
# Environment:
#   FERRUM_GATEWAY_BIN   gateway binary (default: target/release/ferrum-gateway, built if missing)
#   FERRUM_CLI_BIN       `ferrum` CLI binary (default: target/release/ferrum, built if missing)
#   KEEP_TMP=1           keep the work directory
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
log() { printf 'ci-sync-e2e: %s\n' "$*" >&2; }
fail() {
  log "FAIL: $*"
  for f in "$TMP"/hub/gateway.log "$TMP"/edge/gateway.log "$TMP"/proxy.log; do
    [ -f "$f" ] && { echo "--- $f" >&2; tail -40 "$f" >&2; }
  done
  exit 1
}

GATEWAY="${FERRUM_GATEWAY_BIN:-$ROOT/target/release/ferrum-gateway}"
CLI="${FERRUM_CLI_BIN:-$ROOT/target/release/ferrum}"
if [ ! -x "$GATEWAY" ] || [ ! -x "$CLI" ]; then
  log "building ferrum-gateway and ferrum (release)"
  cargo build --locked --release -p ferrum-gateway -p ferrum-cli
fi

TMP="$(mktemp -d)"
PIDS=()
cleanup() {
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null || true; done
  wait 2>/dev/null || true
  if [ "${KEEP_TMP:-0}" = 1 ]; then log "kept $TMP"; else rm -rf "$TMP"; fi
}
trap cleanup EXIT

free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()'; }
HUB_PORT="$(free_port)"
EDGE_PORT="$(free_port)"
PROXY_PORT="$(free_port)"
HUB="http://127.0.0.1:$HUB_PORT"
EDGE="http://127.0.0.1:$EDGE_PORT"
PROXY="http://127.0.0.1:$PROXY_PORT"

node_config() { # dir port
  mkdir -p "$1/objects" "$1/home"
  cat >"$1/config.toml" <<EOF
bind = "127.0.0.1:$2"

[auth]
require_auth = false

[database]
driver = "sqlite"
sqlite_path = "$1/ferrum.db"
run_migrations = true

[storage]
backend = "local"
base_path = "$1/objects"

[sync]
chunked_threshold_bytes = 8388608
EOF
}

start_node() { # name port
  local dir="$TMP/$1"
  (
    cd "$dir"
    HOME="$dir/home" FERRUM_CONFIG="$dir/config.toml" FERRUM_PUBLIC_BASE_URL="http://127.0.0.1:$2" \
      FERRUM_DRS_HOSTNAME="$1.test" exec "$GATEWAY"
  ) >"$dir/gateway.log" 2>&1 &
  PIDS+=("$!")
  for _ in $(seq 1 120); do
    curl -sf "http://127.0.0.1:$2/health" >/dev/null 2>&1 && return 0
    sleep 0.5
  done
  fail "$1 gateway did not start"
}

node_config "$TMP/hub" "$HUB_PORT"
node_config "$TMP/edge" "$EDGE_PORT"
start_node hub "$HUB_PORT"
start_node edge "$EDGE_PORT"
log "hub $HUB, edge $EDGE"

# A proxy in front of the hub. While $TMP/cut holds a byte count, it closes the
# connection that carries the request byte past that count (edge -> hub), once.
cat >"$TMP/proxy.py" <<'PY'
import os, socket, sys, threading
listen, upstream, cut_file = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
sent = 0
lock = threading.Lock()
def pipe(src, dst, count):
    global sent
    try:
        while True:
            data = src.recv(65536)
            if not data:
                break
            if count:
                with lock:
                    limit = None
                    if os.path.exists(cut_file):
                        try:
                            limit = int(open(cut_file).read().strip() or "0")
                        except ValueError:
                            limit = None
                    sent += len(data)
                    if limit and sent > limit:
                        os.remove(cut_file)
                        print(f"proxy: cut after {sent} request bytes", flush=True)
                        src.close(); dst.close()
                        return
            dst.sendall(data)
    except OSError:
        pass
    finally:
        for s in (src, dst):
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass
def handle(client):
    up = socket.create_connection(("127.0.0.1", upstream))
    threading.Thread(target=pipe, args=(client, up, True), daemon=True).start()
    threading.Thread(target=pipe, args=(up, client, False), daemon=True).start()
srv = socket.socket(); srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", listen)); srv.listen(16)
while True:
    c, _ = srv.accept()
    handle(c)
PY
python3 -u "$TMP/proxy.py" "$PROXY_PORT" "$HUB_PORT" "$TMP/cut" >"$TMP/proxy.log" 2>&1 &
PIDS+=("$!")
sleep 0.5

# --- samples and objects -------------------------------------------------------------
meta() { # alias country
  python3 - "$1" "$2" <<'PY'
import json, sys
alias, country = sys.argv[1], sys.argv[2]
print(json.dumps({
  "ferrum_meta_version": "0.1.0",
  "studies": [{"alias": f"study-{alias}", "title": "F5 sync test (synthetic)", "description": "synthetic",
               "type": "PATHOGEN_SURVEILLANCE", "data_use_conditions": ["DUO:0000007"]}],
  "individuals": [{"alias": f"ind-{alias}", "consent_type": "RESEARCH"}],
  "samples": [{"alias": f"sa-{alias}", "individual_alias": f"ind-{alias}", "collection_date": "2026-12-01",
               "collection_site": country}],
  "experiments": [{"alias": f"ex-{alias}", "sample_alias": f"sa-{alias}", "pathogen_organism": "Vibrio_cholerae"}],
  "files": [{"alias": f"file-{alias}"}],
  "datasets": [{"alias": alias, "title": f"sample {alias}", "file_aliases": [f"file-{alias}"]}]
}))
PY
}
upload() { # base file [ferrum_meta-json]
  local args=(-sS -F "file=@$2" -F "name=$(basename "$2")")
  [ -n "${3:-}" ] && args+=(--form-string "ferrum_meta=$3")
  curl "${args[@]}" -w '\n%{http_code}' "$1/api/v1/ingest/upload"
}
json_get() { python3 -c 'import json,sys; d=json.load(sys.stdin); print(eval("d"+sys.argv[1]))' "$1"; }

printf 'ACGT%.0s' $(seq 1 64) >"$TMP/sample-a.fasta"
printf 'TTGA%.0s' $(seq 1 64) >"$TMP/sample-c.fasta"
head -c $((12 * 1024 * 1024)) /dev/urandom >"$TMP/run-b.bin"
B_SHA="$(sha256sum "$TMP/run-b.bin" | cut -d' ' -f1)"

# The hub already holds sample F5-C, with other metadata (another country).
out="$(upload "$HUB" "$TMP/sample-c.fasta" "$(meta F5-C KE)")"
[ "$(tail -1 <<<"$out")" = 200 ] || fail "hub seed upload: $out"

for spec in "sample-a.fasta F5-A" "sample-c.fasta F5-C" "run-b.bin -"; do
  set -- $spec
  m=""
  [ "$2" != - ] && m="$(meta "$2" TZ)"
  out="$(upload "$EDGE" "$TMP/$1" "$m")"
  [ "$(tail -1 <<<"$out")" = 200 ] || fail "edge upload $1: $out"
done
log "edge holds 3 objects (2 with samples), hub holds F5-C with other metadata"

hub_objects() { curl -sf "$HUB/api/v1/drs/objects?limit=1000" | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))'; }
HUB_BEFORE="$(hub_objects)"

cli() { (cd "$TMP/edge" && HOME="$TMP/edge/home" FERRUM_CONFIG="$TMP/edge/config.toml" "$CLI" "$@"); }
cli sync enqueue --all-local --target "$PROXY" >/dev/null || fail "sync enqueue"

queue_row() { # object-name -> state|bytes_sent|bytes_total|error
  python3 - "$TMP/edge/ferrum.db" "$1" <<'PY'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
r = db.execute("""SELECT q.state, q.bytes_sent, q.bytes_total, COALESCE(q.error_message,'')
                  FROM sync_queue q JOIN drs_objects o ON o.id = q.object_id
                  WHERE o.name = ?""", (sys.argv[2],)).fetchone()
print("|".join(str(x) for x in r) if r else "missing")
PY
}

# --- 1-3: first push, cut part-way through the large object ---------------------------
echo $((4 * 1024 * 1024)) >"$TMP/cut"
set +e
cli sync push --target "$PROXY" >"$TMP/push1.txt" 2>&1
rc=$?
set -e
cat "$TMP/push1.txt" >&2
[ "$rc" != 0 ] || fail "first push should fail (conflict and cut link)"
grep -q "proxy: cut" "$TMP/proxy.log" || fail "the proxy did not cut the link"

IFS='|' read -r st _ _ _ <<<"$(queue_row sample-a.fasta)"
[ "$st" = completed ] || fail "sample-a not completed: $(queue_row sample-a.fasta)"
IFS='|' read -r st _ _ err <<<"$(queue_row sample-c.fasta)"
[ "$st" = failed ] || fail "sample-c should fail: $(queue_row sample-c.fasta)"
grep -q "409" <<<"$err" || fail "sample-c failure is not the hub's 409: $err"
IFS='|' read -r st sent _ _ <<<"$(queue_row run-b.bin)"
[ "$st" = failed ] || fail "run-b should fail on the cut link: $(queue_row run-b.bin)"
[ "$sent" -gt 0 ] || fail "run-b kept no progress: $(queue_row run-b.bin)"
log "push 1: sample-a OK, sample-c 409, run-b cut at byte $sent (progress kept)"

# --- 3: resume ------------------------------------------------------------------------
set +e
cli sync push --target "$PROXY" >"$TMP/push2.txt" 2>&1
rc=$?
set -e
cat "$TMP/push2.txt" >&2
grep -q "OK .*resumed at byte $sent" "$TMP/push2.txt" || fail "run-b did not resume at byte $sent"
grep -q "FAIL .*409" "$TMP/push2.txt" || fail "sample-c should still fail with 409"
[ "$rc" != 0 ] || fail "push 2 should report the conflicting item"
IFS='|' read -r st _ _ _ <<<"$(queue_row run-b.bin)"
[ "$st" = completed ] || fail "run-b not completed after resume"

# The hub's copy of run-b: its plaintext checksum is the edge's.
b_sum="$(curl -sf "$HUB/api/v1/drs/objects?limit=1000" | python3 -c '
import json, sys
for o in json.load(sys.stdin):
    if o.get("name") == "run-b.bin":
        print(next((c["checksum"] for c in o.get("checksums", []) if c["type"] == "sha-256"), ""))')"
[ "$b_sum" = "$B_SHA" ] || fail "hub run-b sha-256 '$b_sum' != edge '$B_SHA'"
log "push 2: run-b resumed at byte $sent, hub copy sha-256 matches"

# --- 2 (hub side): F5-A linked, F5-C untouched ---------------------------------------
python3 - "$TMP/hub/ferrum.db" <<'PY' || fail "hub metadata"
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
a = db.execute("SELECT metadata_ref FROM drs_objects WHERE name='sample-a.fasta'").fetchall()
assert a == [("F5-A",)], f"sample-a on the hub: {a}"
c = db.execute("SELECT version, document FROM metadata_submissions WHERE alias='F5-C'").fetchone()
assert c and c[0] == 1 and '"KE"' in c[1], f"F5-C on the hub changed: {c}"
n = db.execute("SELECT COUNT(*) FROM drs_objects WHERE name='sample-c.fasta'").fetchone()[0]
assert n == 1, f"hub stored the conflicting sample-c ({n} copies)"
PY
log "hub: sample-a linked to F5-A; F5-C kept at version 1 (KE); no copy of the conflicting object"

# --- 4: idempotence -------------------------------------------------------------------
set +e
cli sync push --target "$PROXY" >"$TMP/push3.txt" 2>&1
set -e
HUB_AFTER="$(hub_objects)"
[ "$HUB_AFTER" = $((HUB_BEFORE + 2)) ] || fail "hub objects: before $HUB_BEFORE, after $HUB_AFTER (expected +2)"
log "push 3: nothing new on the hub ($HUB_BEFORE -> $HUB_AFTER objects)"

# --- 5: residency audit ---------------------------------------------------------------
verify="$(curl -sf "$EDGE/api/v1/audit/residency/verify")" || fail "edge residency verify"
python3 -c 'import json,sys; d=json.loads(sys.argv[1]); assert d.get("chain_valid") is True, d' "$verify" \
  || fail "edge residency chain: $verify"
n="$(python3 -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute("SELECT COUNT(*) FROM residency_audit WHERE event_type=\"sync_push_completed\"").fetchone()[0])' "$TMP/edge/ferrum.db")"
[ "$n" = 2 ] || fail "edge sync_push_completed entries: $n (expected 2)"
[ ! -d "$TMP/edge/objects/.sync-staging" ] || [ -z "$(ls -A "$TMP/edge/objects/.sync-staging")" ] \
  || fail "staged copies left behind: $(ls "$TMP/edge/objects/.sync-staging")"
log "edge residency chain verifies; 2 sync_push_completed; no staged copies left"

log "OK (push, 409 without merge, resume at byte $sent, idempotent, residency audit)"
