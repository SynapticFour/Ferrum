#!/usr/bin/env bash
# Phase 4 E2E: sync enqueue/status + push to a second Edge hub + beacon federation smoke.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

PROFILE="${CARGO_PROFILE:-release-edge}"
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
HOST_TRIPLE="$(rustc -vV 2>/dev/null | awk '/host:/ {print $2}')"
FERRUM_GATEWAY="${FERRUM_GATEWAY_BIN:-$TARGET_DIR/$PROFILE/ferrum-gateway}"
FERRUM_CLI="${FERRUM_CLI_BIN:-$TARGET_DIR/debug/ferrum}"

if [ ! -x "$FERRUM_CLI" ]; then
  cargo build -p ferrum-cli
fi
# Always rebuild CLI in CI so sync subcommands match current tree.
cargo build -p ferrum-cli >/dev/null
FERRUM_CLI="$TARGET_DIR/debug/ferrum"
if [ ! -x "$FERRUM_GATEWAY" ]; then
  "$ROOT/scripts/build-edge-native.sh" --no-native-cpu --profile "$PROFILE"
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/ferrum-sync-e2e.XXXXXX")"
EDGE_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
HUB_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
PEER_PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
EDGE_BASE="http://127.0.0.1:${EDGE_PORT}"
HUB_BASE="http://127.0.0.1:${HUB_PORT}"
PEER_BASE="http://127.0.0.1:${PEER_PORT}"
PAYLOAD="$TMP/payload.bin"
EDGE_PID="" HUB_PID="" PEER_PID=""

cleanup() {
  for pid in "$EDGE_PID" "$HUB_PID" "$PEER_PID"; do
    if [ -n "${pid:-}" ]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

mkdir -p "$TMP/edge/objects" "$TMP/hub/objects" "$TMP/peer/objects"
# More than three 64 KiB Crypt4GH segments, so re-wrapping and checks cover a real body.
head -c 200000 /dev/urandom >"$PAYLOAD"

write_config() {
  local name=$1 port=$2 db=$3 objects=$4 peer_url=${5:-}
  cat >"$TMP/${name}.toml" <<EOF
bind = "127.0.0.1:${port}"

# NON-PILOT field E2E — production default is require_auth=true
[auth]
require_auth = false

[africa]
offline_first = true
sqlite_path = "${TMP}/${db}"
objects_path = "${objects}"

[sync]
default_target_url = "${HUB_BASE}"

[database]
driver = "sqlite"
sqlite_path = "${TMP}/${db}"
run_migrations = true

[storage]
backend = "local"
base_path = "${objects}"
EOF
  if [ -n "$peer_url" ]; then
    cat >>"$TMP/${name}.toml" <<EOF

[federation]
enabled = true
aggregate_strategy = "union"

[[federation.peers]]
name = "peer-edge"
beacon_endpoint = "${peer_url}/ga4gh/beacon/v2"
timeout_ms = 3000
EOF
  fi
}

write_config edge "$EDGE_PORT" edge.db "$TMP/edge/objects" "$PEER_BASE"
write_config hub "$HUB_PORT" hub.db "$TMP/hub/objects"
write_config peer "$PEER_PORT" peer.db "$TMP/peer/objects"

start_gateway() {
  local cfg=$1
  FERRUM_CONFIG="$cfg" FERRUM_GATEWAY_BIN="$FERRUM_GATEWAY" "$FERRUM_CLI" demo start --edge >/dev/null 2>&1 &
  echo $!
}

wait_health() {
  local base=$1
  for _ in $(seq 1 40); do
    if curl -sf "${base}/health" >/dev/null 2>&1; then
      return 0
    fi
    sleep 0.25
  done
  echo "ci-field-sync-e2e: timeout waiting for ${base}/health" >&2
  return 1
}

EDGE_PID="$(start_gateway "$TMP/edge.toml")"
HUB_PID="$(start_gateway "$TMP/hub.toml")"
PEER_PID="$(start_gateway "$TMP/peer.toml")"

wait_health "$EDGE_BASE"
wait_health "$HUB_BASE"
wait_health "$PEER_BASE"

echo "ci-field-sync-e2e: ingest on edge node"
curl -sf -X POST "${EDGE_BASE}/api/v1/ingest/upload" \
  -F "file=@${PAYLOAD};filename=sync-test.bin" \
  -F "name=sync-test.bin" >/dev/null

export FERRUM_CONFIG="$TMP/edge.toml"
"$FERRUM_CLI" sync enqueue --all-local --target "$HUB_BASE"
status="$("$FERRUM_CLI" sync status)" # read to the end first: grep -q closes the pipe early
grep -q pending <<<"$status"
"$FERRUM_CLI" sync push --target "$HUB_BASE" --dry-run
"$FERRUM_CLI" sync push --target "$HUB_BASE" | tee "$TMP/push.log"
status="$("$FERRUM_CLI" sync status)" # read to the end first: grep -q closes the pipe early
grep -q completed <<<"$status"
# The edge fetched the hub's key and printed its fingerprint.
grep -q "Hub Crypt4GH key 'node' fingerprint sha256:" "$TMP/push.log"

echo "ci-field-sync-e2e: hub holds the object as Crypt4GH for its own key (ADR-041, decision A)"
python3 - "$TMP" "$HUB_BASE" "$PAYLOAD" <<'PY'
import json, sqlite3, sys, urllib.request
tmp, hub, payload = sys.argv[1], sys.argv[2], open(sys.argv[3], "rb").read()

def rows(db):
    c = sqlite3.connect(f"{tmp}/{db}")
    return c.execute("SELECT o.id, o.size, r.is_encrypted, r.crypt4gh_key_id, r.storage_key "
                     "FROM drs_objects o JOIN storage_references r ON r.object_id = o.id").fetchall()

def header_len(b):
    assert b[:8] == b"crypt4gh", b[:8]
    n, pos = int.from_bytes(b[12:16], "little"), 16
    for _ in range(n):
        pos += int.from_bytes(b[pos:pos + 4], "little")
    return pos

(edge_id, edge_size, edge_enc, _, edge_key), = rows("edge.db")
(hub_id, hub_size, hub_enc, hub_key_id, hub_key), = rows("hub.db")
assert edge_enc == 1 and hub_enc == 1, (edge_enc, hub_enc)
assert hub_key_id == "node", hub_key_id
assert edge_size == hub_size == len(payload), (edge_size, hub_size, len(payload))
streamed = urllib.request.urlopen(f"{hub}/api/v1/drs/objects/{hub_id}/stream").read()
assert streamed == payload, "hub /stream must return the original bytes (not edge ciphertext)"
edge_file = open(f"{tmp}/edge/objects/{edge_key}", "rb").read()
hub_file = open(f"{tmp}/hub/objects/{hub_key}", "rb").read()
he, hh = header_len(edge_file), header_len(hub_file)
assert edge_file[:he] != hub_file[:hh], "header must be re-wrapped for the hub"
assert edge_file[he:] == hub_file[hh:], "body must travel unchanged"
print("hub object", hub_id, "encrypted for", hub_key_id, "size", hub_size, "stream OK, body unchanged")
PY

EXPORT="$TMP/sneakernet.tar.gz"
# Offline export: the hub key must be pinned. Without it, encrypted objects are refused.
if "$FERRUM_CLI" sync export --output "$TMP/refused.tar.gz" 2>"$TMP/export.err"; then
  echo "ci-field-sync-e2e: export of encrypted objects without the hub key must fail" >&2; exit 1
fi
grep -q "hub's public key" "$TMP/export.err"
FERRUM_SYNC__HUB_PUBLIC_KEY="$TMP/hub/objects-keys/node.pub" \
  "$FERRUM_CLI" sync export --output "$EXPORT"
test -s "$EXPORT"
python3 - "$TMP" "$EXPORT" <<'PY'
import json, sqlite3, sys, tarfile
tmp, export = sys.argv[1], sys.argv[2]
def header_len(b):
    assert b[:8] == b"crypt4gh"
    n, pos = int.from_bytes(b[12:16], "little"), 16
    for _ in range(n):
        pos += int.from_bytes(b[pos:pos + 4], "little")
    return pos
with tarfile.open(export) as t:
    manifest = json.load(t.extractfile("manifest.json"))
    obj, = manifest["objects"]
    assert manifest["version"] == "2" and obj["encrypted"] and obj["crypt4gh_key_id"] == "node", obj
    bundled = t.extractfile(obj["path"]).read()
(edge_key,), = sqlite3.connect(f"{tmp}/edge.db").execute("SELECT storage_key FROM storage_references").fetchall()
edge_file = open(f"{tmp}/edge/objects/{edge_key}", "rb").read()
he, hb = header_len(edge_file), header_len(bundled)
assert edge_file[:he] != bundled[:hb], "bundle header must be for the hub"
assert edge_file[he:] == bundled[hb:], "bundle body unchanged"
print("bundle object re-wrapped for hub key", obj["crypt4gh_key_id"])
PY

echo "ci-field-sync-e2e: beacon federation smoke (edge → peer)"
# The federated query should not error when peer is unreachable or returns empty
curl -sf "${EDGE_BASE}/api/v1/beacon/federated/g_variants?referenceName=1&start=1&referenceBases=A&alternateBases=T" \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); assert "responseSummary" in d'

echo "ci-field-sync-e2e: OK (enqueue, push, export, federation query)"
