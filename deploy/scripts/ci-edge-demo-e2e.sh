#!/usr/bin/env bash
# End-to-end smoke test: `ferrum demo start --edge` (SQLite + local DRS ingest/stream).
# Requires: curl, python3, cargo-built ferrum-cli + ferrum-gateway (or set FERRUM_*_BIN).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

PROFILE="${CARGO_PROFILE:-release-edge}"
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
HOST_TRIPLE="$(rustc -vV 2>/dev/null | awk '/host:/ {print $2}')"
FERRUM_GATEWAY="${FERRUM_GATEWAY_BIN:-$TARGET_DIR/$HOST_TRIPLE/$PROFILE/ferrum-gateway}"
if [ ! -x "$FERRUM_GATEWAY" ]; then
  FERRUM_GATEWAY="$TARGET_DIR/$PROFILE/ferrum-gateway"
fi
FERRUM_CLI="${FERRUM_CLI_BIN:-$TARGET_DIR/debug/ferrum}"

if [ ! -x "$FERRUM_CLI" ]; then
  echo "ci-edge-demo-e2e: building ferrum-cli..." >&2
  cargo build -p ferrum-cli
fi
echo "ci-edge-demo-e2e: building edge gateway ($PROFILE)..." >&2
"$ROOT/scripts/build-edge-native.sh" --no-native-cpu --profile "$PROFILE"
FERRUM_GATEWAY="$TARGET_DIR/$PROFILE/ferrum-gateway"
if [ -n "$HOST_TRIPLE" ] && [ -x "$TARGET_DIR/$HOST_TRIPLE/$PROFILE/ferrum-gateway" ]; then
  FERRUM_GATEWAY="$TARGET_DIR/$HOST_TRIPLE/$PROFILE/ferrum-gateway"
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/ferrum-laptop-e2e.XXXXXX")"
PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
BASE="http://127.0.0.1:${PORT}"
LOG="$TMP/demo.log"
PAYLOAD="$TMP/payload.bin"
CLI_PID=""

cleanup() {
  if [ -n "${CLI_PID:-}" ]; then
    for pid in $(pgrep -P "$CLI_PID" 2>/dev/null || true); do
      kill "$pid" 2>/dev/null || true
    done
    kill "$CLI_PID" 2>/dev/null || true
    wait "$CLI_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

mkdir -p "$TMP/objects"
printf '%s' 'GA4GH edge demo offline E2E payload' >"$PAYLOAD"

cat >"$TMP/config.toml" <<EOF
bind = "127.0.0.1:${PORT}"

# NON-PILOT: this job is unauthenticated ingest/stream smoke. Production default is true.
[auth]
require_auth = false

[africa]
offline_first = true
sqlite_path = "${TMP}/ferrum.db"
objects_path = "${TMP}/objects"
EOF

export FERRUM_CONFIG="$TMP/config.toml"
export FERRUM_GATEWAY_BIN="$FERRUM_GATEWAY"

echo "ci-edge-demo-e2e: starting ferrum demo start --edge on ${BASE} (log: ${LOG})"
"$FERRUM_CLI" demo start --edge >>"$LOG" 2>&1 &
CLI_PID=$!

ready=0
for i in $(seq 1 40); do
  if curl -sf "${BASE}/health" >/dev/null 2>&1; then
    ready=1
    break
  fi
  if ! kill -0 "$CLI_PID" 2>/dev/null; then
    echo "ci-edge-demo-e2e: ferrum demo exited before health check (see log):" >&2
    tail -80 "$LOG" >&2 || true
    exit 1
  fi
  sleep 0.25
done

if [ "$ready" -ne 1 ]; then
  echo "ci-edge-demo-e2e: gateway not healthy after 10s" >&2
  tail -80 "$LOG" >&2 || true
  exit 1
fi

echo "ci-edge-demo-e2e: health OK"

code_si=$(curl -s -o /dev/null -w "%{http_code}" "${BASE}/ga4gh/drs/v1/service-info" || echo "000")
if [ "$code_si" != "200" ]; then
  echo "ci-edge-demo-e2e: DRS service-info expected 200, got ${code_si}" >&2
  exit 1
fi

ingest_json="$(curl -sf -F "file=@${PAYLOAD};type=application/octet-stream" \
  "${BASE}/api/v1/drs/ingest/file")"
object_id="$(printf '%s' "$ingest_json" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
if [ -z "$object_id" ]; then
  echo "ci-edge-demo-e2e: missing object id in ingest response: ${ingest_json}" >&2
  exit 1
fi

meta_code=$(curl -s -o /dev/null -w "%{http_code}" "${BASE}/ga4gh/drs/v1/objects/${object_id}" || echo "000")
if [ "$meta_code" != "200" ]; then
  echo "ci-edge-demo-e2e: GET object expected 200, got ${meta_code}" >&2
  exit 1
fi

curl -sf "${BASE}/api/v1/drs/objects/${object_id}/stream" -o "$TMP/downloaded.bin"
if ! cmp -s "$PAYLOAD" "$TMP/downloaded.bin"; then
  echo "ci-edge-demo-e2e: stream bytes mismatch" >&2
  exit 1
fi

health_json="$(curl -sf "${BASE}/health")"
echo "$health_json" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert "disk" in d and d["disk"].get("free_bytes",0)>0, d'
echo "ci-edge-demo-e2e: /health disk OK"

# Chunked resume upload via /api/v1/ingest/upload/chunk (two 100-byte halves)
python3 -c 'open("'"$TMP"'/full-chunk.bin","wb").write(bytes(range(200)))'
head -c 100 "$TMP/full-chunk.bin" >"$TMP/chunk1.bin"
tail -c +101 "$TMP/full-chunk.bin" >"$TMP/chunk2.bin"
chunk1_json="$(curl -sf -F "file=@${TMP}/chunk1.bin" -F "total_bytes=200" -F "chunk_offset=0" \
  "${BASE}/api/v1/ingest/upload/chunk")"
token="$(printf '%s' "$chunk1_json" | python3 -c 'import json,sys; print(json.load(sys.stdin)["upload_token"])')"
chunk2_json="$(curl -sf -F "file=@${TMP}/chunk2.bin" -F "upload_token=${token}" \
  -F "total_bytes=200" -F "chunk_offset=100" "${BASE}/api/v1/ingest/upload/chunk")"
complete="$(printf '%s' "$chunk2_json" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("complete"))')"
if [ "$complete" != "True" ] && [ "$complete" != "true" ]; then
  echo "ci-edge-demo-e2e: chunked upload not complete: ${chunk2_json}" >&2
  exit 1
fi
echo "ci-edge-demo-e2e: chunked upload OK"

# A refused upload answers with a structured error body: here the checksum does not fit. This used to
# send an empty file and expected it to fail for want of a key, but an empty file was refused before.
echo "not what was announced" > "$TMP/fail.bin"
fail_resp="$(curl -s -F "file=@${TMP}/fail.bin;type=application/octet-stream" \
  -F "expected_sha256=0000000000000000000000000000000000000000000000000000000000000000" \
  "${BASE}/api/v1/ingest/upload" || true)"
fail_status="$(printf '%s' "$fail_resp" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("status",""))' 2>/dev/null || echo "")"
if [ "$fail_status" = "failed" ]; then
  printf '%s' "$fail_resp" | python3 -c 'import json,sys; d=json.load(sys.stdin); err=d.get("error") or {}; assert err.get("message"), err'
  echo "ci-edge-demo-e2e: failed ingest job error body OK"
elif printf '%s' "$fail_resp" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d.get("code")' 2>/dev/null; then
  echo "ci-edge-demo-e2e: ingest validation error JSON OK"
else
  echo "ci-edge-demo-e2e: expected failed job or validation error for a wrong checksum, got: ${fail_resp}" >&2
  exit 1
fi

echo "ci-edge-demo-e2e: OK (demo start --edge, ingest, metadata, stream, disk health, chunked upload)"
