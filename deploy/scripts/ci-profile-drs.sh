#!/usr/bin/env bash
# ADR-043 profile `drs`: the proofs a profile needs before it is released.
#   1. cargo tree: no crate outside the profile.
#   2. Routes: the profile's endpoints answer, every other service answers 404.
#   3. HelixTest DRS, profile ga4gh-drs (when HELIXTEST_DIR points at a checkout).
#   4. Streaming memory: a 256 MiB upload and download raise the gateway's
#      peak memory by less than MEMORY_BUDGET_MIB.
#
# Env:
#   FERRUM_GATEWAY_BIN   prebuilt profile-drs gateway (default: build it, release)
#   HELIXTEST_DIR        HelixTest checkout; step 3 is skipped when unset (needs sqlite3)
#   MEMORY_BUDGET_MIB    default 64
#   STREAM_MIB           default 256
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

FEATURES=(--no-default-features --features profile-drs)
MEMORY_BUDGET_MIB="${MEMORY_BUDGET_MIB:-64}"
STREAM_MIB="${STREAM_MIB:-256}"

log() { echo "ci-profile-drs: $*" >&2; }
fail() {
  echo "ci-profile-drs: FAIL: $*" >&2
  exit 1
}

# --- 1. cargo tree --------------------------------------------------------------
log "1/4 cargo tree (profile-drs)"
crates="$(cargo tree --locked -p ferrum-gateway "${FEATURES[@]}" -e normal --prefix none \
  | grep -oE '^ferrum-[a-z0-9-]+' | sort -u)"
echo "$crates" | sed 's/^/  /' >&2
for forbidden in ferrum-beacon ferrum-htsget ferrum-wes ferrum-tes ferrum-trs \
  ferrum-federation ferrum-reference ferrum-drs-beacon ferrum-passports \
  ferrum-cohorts ferrum-workspaces ferrum-discovery; do
  if echo "$crates" | grep -qx "$forbidden"; then
    fail "$forbidden is in the profile-drs dependency tree"
  fi
done
for required in ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-crypt4gh; do
  echo "$crates" | grep -qx "$required" || fail "$required missing from profile-drs"
done

# --- the gateway ------------------------------------------------------------------
GATEWAY="${FERRUM_GATEWAY_BIN:-}"
if [ -z "$GATEWAY" ]; then
  log "building ferrum-gateway (profile-drs, release)"
  cargo build --locked --release -p ferrum-gateway "${FEATURES[@]}"
  TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
  GATEWAY="$TARGET_DIR/release/ferrum-gateway"
fi
[ -x "$GATEWAY" ] || fail "gateway binary not found: $GATEWAY"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/ferrum-profile-drs.XXXXXX")"
PORT="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')"
BASE="http://127.0.0.1:${PORT}"
GW_PID=""
cleanup() {
  if [ -n "$GW_PID" ]; then
    kill "$GW_PID" 2>/dev/null || true
    wait "$GW_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP"
}
trap cleanup EXIT INT TERM

mkdir -p "$TMP/home" "$TMP/objects"
# NON-PILOT: unauthenticated profile smoke. Production default is require_auth=true.
{
  printf 'bind = "127.0.0.1:%s"\n\n' "$PORT"
  printf '[auth]\nrequire_auth = false\n\n'
  printf '[africa]\noffline_first = true\nsqlite_path = "%s"\nobjects_path = "%s"\n\n' \
    "$TMP/ferrum.db" "$TMP/objects"
  printf '[database]\ndriver = "sqlite"\nsqlite_path = "%s"\nrun_migrations = true\n\n' \
    "$TMP/ferrum.db"
  printf '[storage]\nbackend = "local"\nbase_path = "%s"\n' "$TMP/objects"
} >"$TMP/config.toml"

start_gateway() {
  (
    cd "$TMP"
    HOME="$TMP/home" FERRUM_CONFIG="$TMP/config.toml" FERRUM_PUBLIC_BASE_URL="$BASE" \
      FERRUM_DRAIN_TIMEOUT_SECS=2 \
      exec "$GATEWAY" >>"$TMP/gateway.log" 2>&1
  ) &
  GW_PID=$!
  for _ in $(seq 1 60); do
    curl -sf "$BASE/health" >/dev/null 2>&1 && break
    kill -0 "$GW_PID" 2>/dev/null || { tail -50 "$TMP/gateway.log" >&2; fail "gateway exited"; }
    sleep 0.5
  done
  curl -sf "$BASE/health" >/dev/null || { tail -50 "$TMP/gateway.log" >&2; fail "gateway not healthy on $BASE"; }
  # The subshell execs the gateway, so GW_PID is the serving process.
  log "gateway up on $BASE (pid $GW_PID)"
}

stop_gateway() {
  kill "$GW_PID" 2>/dev/null || true
  wait "$GW_PID" 2>/dev/null || true
  GW_PID=""
}

start_gateway

# --- 2. routes ------------------------------------------------------------------------
log "2/4 routes"
status() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
for path in \
  /health \
  /ga4gh/drs/v1/service-info \
  /ga4gh/drs/v1/openapi.json \
  /api/v1/drs/objects \
  /api/v1/ingest/jobs \
  /api/v1/sync/status \
  /api/v1/crypt4gh/service-info; do
  code="$(status "$BASE$path")"
  [ "$code" = "200" ] || fail "$path answered $code, expected 200"
done
for path in \
  /ga4gh/beacon/v2/info \
  /api/v1/beacon/g_variants \
  /ga4gh/htsget/v1/reads/service-info \
  /ga4gh/wes/v1/service-info \
  /ga4gh/tes/v1/service-info \
  /ga4gh/trs/v2/service-info \
  /passports/v1/visas \
  /api/v1/outbreak/policies \
  /api/v1/audit/residency/verify \
  /api/v1/references \
  /cohorts/v1/cohorts \
  /workspaces/v1/workspaces \
  /admin/security-events \
  /access/v1/datasets; do
  code="$(status "$BASE$path")"
  [ "$code" = "404" ] || fail "$path answered $code, expected 404 (not in profile drs)"
done

# --- 3. HelixTest DRS -----------------------------------------------------------------
if [ -n "${HELIXTEST_DIR:-}" ]; then
  log "3/4 HelixTest DRS (profile ga4gh-drs)"
  # HelixTest asks for `test-object-1`; its seed script writes that id while the
  # gateway is stopped (the public ingest route assigns its own ids).
  stop_gateway
  FERRUM_SQLITE_PATH="$TMP/ferrum.db" FERRUM_OBJECTS_DIR="$TMP/objects" GATEWAY_BASE="$BASE" \
    bash "$HELIXTEST_DIR/helixtest/fixtures/edge/seed-drs-test-object.sh" >&2 \
    || fail "seed test-object-1"
  start_gateway
  code="$(status "$BASE/ga4gh/drs/v1/objects/test-object-1")"
  [ "$code" = "200" ] || fail "fixture test-object-1 answered $code"
  (
    cd "$HELIXTEST_DIR"
    DRS_URL="$BASE/ga4gh/drs/v1" \
      cargo run --locked --bin helixtest --release -- --all --profile ga4gh-drs --fail-level 2
  ) || { tail -50 "$TMP/gateway.log" >&2; fail "HelixTest DRS"; }
else
  log "3/4 HelixTest DRS skipped (HELIXTEST_DIR not set)"
fi

# --- 4. streaming memory --------------------------------------------------------------
log "4/4 streaming memory (${STREAM_MIB} MiB, budget ${MEMORY_BUDGET_MIB} MiB)"
[ -r "/proc/$GW_PID/status" ] || fail "no /proc/$GW_PID/status (Linux only)"
peak_kib() { awk '/^VmHWM:/ {print $2}' "/proc/$GW_PID/status"; }

head -c $((1 << 20)) /dev/urandom >"$TMP/warm.bin"
curl -sf -F "name=warm.bin" -F "file=@$TMP/warm.bin" "$BASE/api/v1/drs/ingest/file" >/dev/null \
  || fail "warm-up upload"

head -c $((STREAM_MIB << 20)) /dev/urandom >"$TMP/big.bin"
want="$(sha256sum "$TMP/big.bin" | cut -d' ' -f1)"

before="$(peak_kib)"
resp="$(curl -sf -F "name=big.bin" -F "file=@$TMP/big.bin" "$BASE/api/v1/drs/ingest/file")" \
  || fail "upload of ${STREAM_MIB} MiB"
after="$(peak_kib)"
grew=$(((after - before) / 1024))
log "upload: peak memory +${grew} MiB"
[ "$grew" -lt "$MEMORY_BUDGET_MIB" ] || fail "upload raised peak memory by ${grew} MiB"

id="$(printf '%s' "$resp" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
rm -f "$TMP/big.bin"
before="$(peak_kib)"
curl -sf "$BASE/api/v1/drs/objects/$id/stream" -o "$TMP/down.bin" || fail "download of $id"
after="$(peak_kib)"
grew=$(((after - before) / 1024))
log "download: peak memory +${grew} MiB"
[ "$grew" -lt "$MEMORY_BUDGET_MIB" ] || fail "download raised peak memory by ${grew} MiB"
got="$(sha256sum "$TMP/down.bin" | cut -d' ' -f1)"
[ "$got" = "$want" ] || fail "downloaded bytes differ (sha256 $got, want $want)"

log "OK (cargo tree, routes, ${HELIXTEST_DIR:+HelixTest DRS, }${STREAM_MIB} MiB streaming)"
