#!/usr/bin/env bash
# ADR-043: the proofs a gateway profile needs before it is released.
#   1. cargo tree: no crate outside the profile.
#   2. Routes: the profile's endpoints answer, every other service answers 404.
#   3. HelixTest for exactly the profile's standards (when HELIXTEST_DIR is set).
#   4. Streaming memory (profiles with DRS): a 256 MiB upload and download raise
#      the gateway's peak memory by less than MEMORY_BUDGET_MIB.
#   5. compute only, when `nextflow` is on PATH: WES runs a Nextflow workflow
#      itself (FERRUM_WES_EXECUTOR=local) with workflow_params and a workflow_attachment.
#
# ADR-044 adds one profile per GA4GH standard (trs, beacon, htsget, wes, tes) with
# the same proofs: only that standard's crates and routes, HelixTest for it alone.
#
# Usage: ci-profile.sh drs|edge|compute|trs|beacon|htsget|wes|tes
#
# Env:
#   FERRUM_GATEWAY_BIN   prebuilt gateway for the profile (default: build it, release)
#   HELIXTEST_DIR        HelixTest checkout; step 3 is skipped when unset (needs sqlite3,
#                        or psql for compute)
#   PROFILE_DATABASE_URL compute, trs, wes, tes: an empty Postgres database (required)
#   MEMORY_BUDGET_MIB    default 64
#   STREAM_MIB           default 256
set -euo pipefail

PROFILE="${1:-}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

MEMORY_BUDGET_MIB="${MEMORY_BUDGET_MIB:-64}"
STREAM_MIB="${STREAM_MIB:-256}"

log() { echo "ci-profile-${PROFILE}: $*" >&2; }
fail() {
  echo "ci-profile-${PROFILE}: FAIL: $*" >&2
  exit 1
}

# Endpoints every profile serves: DRS 1.4, the Ferrum DRS API and Crypt4GH.
DRS_ROUTES=(
  /health
  /ga4gh/drs/v1/service-info
  /ga4gh/drs/v1/openapi.json
  /api/v1/drs/objects
  /api/v1/ingest/jobs
  /api/v1/sync/status
  /api/v1/crypt4gh/service-info
)
# Services no released profile below `full` serves.
FULL_ONLY_ROUTES=(
  /ga4gh/wes/v1/service-info
  /ga4gh/tes/v1/service-info
  /ga4gh/trs/v2/service-info
  /passports/v1/visas
  /cohorts/v1/cohorts
  /workspaces/v1/workspaces
  /admin/security-events
  /access/v1/datasets
)
FULL_ONLY_CRATES=(ferrum-wes ferrum-tes ferrum-trs ferrum-passports ferrum-cohorts
  ferrum-workspaces ferrum-discovery)
BEACON_CRATES=(ferrum-beacon ferrum-federation ferrum-reference ferrum-drs-beacon)
DRS_CRATES=(ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-sync ferrum-drs-beacon)
# Every GA4GH service; a single-standard profile answers 404 on all but its own.
ALL_SERVICE_ROUTES=(
  /ga4gh/drs/v1/service-info
  /api/v1/drs/objects
  /api/v1/ingest/jobs
  /api/v1/sync/status
  /api/v1/crypt4gh/service-info
  /ga4gh/beacon/v2/info
  /api/v1/beacon/g_variants/query
  /ga4gh/htsget/v1/reads/service-info
  /ga4gh/wes/v1/service-info
  /ga4gh/tes/v1/service-info
  /ga4gh/trs/v2/service-info
  /passports/v1/visas
  /cohorts/v1/cohorts
  /workspaces/v1/workspaces
  /admin/security-events
  /access/v1/datasets
  /api/v1/outbreak/policies
  /api/v1/audit/residency/verify
  /api/v1/references
)
# Routes $1.. are the profile's own: ROUTES_404 becomes every other service route.
others_404() {
  local r own
  ROUTES_404=()
  for r in "${ALL_SERVICE_ROUTES[@]}"; do
    for own in "$@"; do [ "$r" = "$own" ] && continue 2; done
    ROUTES_404+=("$r")
  done
}
# Every crate of a standard other than the profile's own.
STANDARD_CRATES=(ferrum-trs ferrum-wes ferrum-tes ferrum-htsget ferrum-passports
  ferrum-cohorts ferrum-workspaces ferrum-discovery "${BEACON_CRATES[@]}" "${DRS_CRATES[@]}")
forbid_except() {
  local c own
  FORBIDDEN=()
  for c in "${STANDARD_CRATES[@]}"; do
    for own in "$@"; do [ "$c" = "$own" ] && continue 2; done
    FORBIDDEN+=("$c")
  done
}
USES_POSTGRES=0
HAS_DRS=1

case "$PROFILE" in
  drs)
    FEATURES=(--no-default-features --features profile-drs)
    FORBIDDEN=("${FULL_ONLY_CRATES[@]}" "${BEACON_CRATES[@]}" ferrum-htsget)
    REQUIRED=(ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-crypt4gh)
    ROUTES_200=("${DRS_ROUTES[@]}")
    ROUTES_404=(
      "${FULL_ONLY_ROUTES[@]}"
      /ga4gh/beacon/v2/info
      /api/v1/beacon/g_variants/query
      /ga4gh/htsget/v1/reads/service-info
      /api/v1/outbreak/policies
      /api/v1/audit/residency/verify
      /api/v1/references
    )
    ;;
  edge)
    # DRS, Beacon (with Outbreak Mode, residency audit, reference data), htsget
    # and Crypt4GH on SQLite: the edge binary and the `-edge` image.
    FEATURES=(--no-default-features --features profile-edge)
    FORBIDDEN=("${FULL_ONLY_CRATES[@]}")
    REQUIRED=(ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-crypt4gh ferrum-embed
      "${BEACON_CRATES[@]}" ferrum-htsget)
    ROUTES_200=(
      "${DRS_ROUTES[@]}"
      /ga4gh/beacon/v2/info
      /ga4gh/beacon/v2/filtering_terms
      /ga4gh/htsget/v1/reads/service-info
      /ga4gh/htsget/v1/variants/service-info
      /api/v1/audit/residency/verify
      /api/v1/references
    )
    ROUTES_404=("${FULL_ONLY_ROUTES[@]}" /swagger-ui/)
    ;;
  compute)
    # DRS (as in `drs`) plus WES, TES and TRS on Postgres: the runtime of BRA standalone.
    FEATURES=(--no-default-features --features profile-compute)
    FORBIDDEN=("${BEACON_CRATES[@]}" ferrum-htsget ferrum-passports ferrum-cohorts
      ferrum-workspaces ferrum-discovery)
    REQUIRED=(ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-crypt4gh ferrum-wes
      ferrum-tes ferrum-trs)
    ROUTES_200=(
      "${DRS_ROUTES[@]}"
      /ga4gh/wes/v1/service-info
      /ga4gh/tes/v1/service-info
      /ga4gh/trs/v2/service-info
      /ga4gh/trs/v2/tools
    )
    ROUTES_404=(
      /ga4gh/beacon/v2/info
      /api/v1/beacon/g_variants/query
      /ga4gh/htsget/v1/reads/service-info
      /passports/v1/visas
      /cohorts/v1/cohorts
      /workspaces/v1/workspaces
      /admin/security-events
      /access/v1/datasets
      /api/v1/outbreak/policies
      /api/v1/audit/residency/verify
      /api/v1/references
    )
    USES_POSTGRES=1
    ;;
  trs)
    FEATURES=(--no-default-features --features profile-trs)
    forbid_except ferrum-trs
    REQUIRED=(ferrum-trs)
    ROUTES_200=(/health /ga4gh/trs/v2/service-info /ga4gh/trs/v2/tools)
    others_404 /ga4gh/trs/v2/service-info
    USES_POSTGRES=1
    HAS_DRS=0
    ;;
  wes)
    FEATURES=(--no-default-features --features profile-wes)
    forbid_except ferrum-wes
    REQUIRED=(ferrum-wes)
    ROUTES_200=(/health /ga4gh/wes/v1/service-info /ga4gh/wes/v1/runs)
    others_404 /ga4gh/wes/v1/service-info
    USES_POSTGRES=1
    HAS_DRS=0
    ;;
  tes)
    FEATURES=(--no-default-features --features profile-tes)
    forbid_except ferrum-tes
    REQUIRED=(ferrum-tes)
    ROUTES_200=(/health /ga4gh/tes/v1/service-info /ga4gh/tes/v1/tasks)
    others_404 /ga4gh/tes/v1/service-info
    USES_POSTGRES=1
    HAS_DRS=0
    ;;
  beacon)
    # Beacon v2 with its filters, federation and reference data on SQLite. Variants
    # come from `ferrum beacon-index`; there is no DRS to upload them through.
    FEATURES=(--no-default-features --features profile-beacon)
    forbid_except ferrum-beacon ferrum-federation ferrum-reference
    REQUIRED=(ferrum-beacon ferrum-federation ferrum-reference)
    ROUTES_200=(/health /ga4gh/beacon/v2/info /ga4gh/beacon/v2/filtering_terms
      /api/v1/references /api/v1/audit/residency/verify)
    others_404 /ga4gh/beacon/v2/info /api/v1/beacon/g_variants/query /api/v1/references \
      /api/v1/audit/residency/verify
    HAS_DRS=0
    ;;
  htsget)
    # htsget serves reads and variants stored as DRS objects, so DRS comes with it.
    FEATURES=(--no-default-features --features profile-htsget)
    forbid_except ferrum-htsget ferrum-drs ferrum-drs-ext ferrum-drs-policy ferrum-sync
    REQUIRED=(ferrum-htsget ferrum-drs ferrum-drs-ext ferrum-drs-policy)
    ROUTES_200=("${DRS_ROUTES[@]}" /ga4gh/htsget/v1/reads/service-info
      /ga4gh/htsget/v1/variants/service-info)
    others_404 "${DRS_ROUTES[@]}" /ga4gh/htsget/v1/reads/service-info
    ;;
  *)
    echo "usage: $0 drs|edge|compute|trs|beacon|htsget|wes|tes" >&2
    exit 2
    ;;
esac
if [ "$USES_POSTGRES" = 1 ] && [ -z "${PROFILE_DATABASE_URL:-}" ]; then
  echo "ci-profile-${PROFILE}: set PROFILE_DATABASE_URL to an empty Postgres database" >&2
  exit 2
fi

# --- 1. cargo tree --------------------------------------------------------------
log "1/4 cargo tree (${FEATURES[*]})"
crates="$(cargo tree --locked -p ferrum-gateway "${FEATURES[@]}" -e normal --prefix none \
  | grep -oE '^ferrum-[a-z0-9-]+' | sort -u)"
echo "$crates" | sed 's/^/  /' >&2
for forbidden in "${FORBIDDEN[@]}"; do
  if echo "$crates" | grep -qx "$forbidden"; then
    fail "$forbidden is in the $PROFILE dependency tree"
  fi
done
for required in "${REQUIRED[@]}"; do
  echo "$crates" | grep -qx "$required" || fail "$required missing from profile $PROFILE"
done

# --- the gateway ------------------------------------------------------------------
GATEWAY="${FERRUM_GATEWAY_BIN:-}"
if [ -z "$GATEWAY" ]; then
  log "building ferrum-gateway (${FEATURES[*]}, release)"
  cargo build --locked --release -p ferrum-gateway "${FEATURES[@]}"
  TARGET_DIR="$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
  GATEWAY="$TARGET_DIR/release/ferrum-gateway"
fi
[ -x "$GATEWAY" ] || fail "gateway binary not found: $GATEWAY"

TMP="$(mktemp -d "${TMPDIR:-/tmp}/ferrum-profile-${PROFILE}.XXXXXX")"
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
# The storage root is only in the config file (FERRUM_STORAGE__* and
# FERRUM_OBJECTS_DIR are cleared below), so every service must take it from there.
{
  printf 'bind = "127.0.0.1:%s"\n\n' "$PORT"
  printf '[auth]\nrequire_auth = false\n\n'
  if [ "$USES_POSTGRES" = 1 ]; then
    printf '[database]\ndriver = "postgres"\nurl = "%s"\nrun_migrations = true\n\n' \
      "$PROFILE_DATABASE_URL"
  else
    printf '[africa]\noffline_first = true\nsqlite_path = "%s"\nobjects_path = "%s"\n\n' \
      "$TMP/ferrum.db" "$TMP/objects"
    printf '[database]\ndriver = "sqlite"\nsqlite_path = "%s"\nrun_migrations = true\n\n' \
      "$TMP/ferrum.db"
  fi
  printf '[storage]\nbackend = "local"\nbase_path = "%s"\n' "$TMP/objects"
} >"$TMP/config.toml"

start_gateway() {
  (
    cd "$TMP"
    unset FERRUM_STORAGE__LOCAL_PATH FERRUM_STORAGE__BASE_PATH FERRUM_OBJECTS_DIR
    if [ "${WES_LOCAL:-0}" = 1 ]; then
      export FERRUM_WES_EXECUTOR=local FERRUM_WES_WORK_DIR="$TMP/wes-runs" \
        NXF_HOME="$TMP/nextflow" NXF_OFFLINE=true \
        FERRUM_WES_ALLOWED_WORKFLOW_SOURCES="file://$ROOT/profiles/compute/fixtures/"
    elif [ "$USES_POSTGRES" = 1 ]; then
      # NON-PILOT, as in conformance.yml: TES noop with HelixTest stubs, so WES/TES
      # lifecycle checks see state sequences. Real execution is a separate proof.
      export FERRUM_TES_BACKEND=noop FERRUM_TES_HELIXTEST_STUB=1 FERRUM_WES_HELIXTEST_STUBS=1
    fi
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

if [ "$PROFILE" = beacon ]; then
  # Before the gateway starts, as an operator would load a VCF on a beacon-only node.
  log "beacon-index profiles/edge/fixtures/edge-variants.vcf.gz"
  (
    cd "$TMP"
    HOME="$TMP/home" FERRUM_CONFIG="$TMP/config.toml" \
      "$GATEWAY" beacon-index --access-level public "$ROOT/profiles/edge/fixtures/edge-variants.vcf.gz"
  ) >&2 || fail "ferrum beacon-index"
fi

start_gateway

# --- 2. routes ------------------------------------------------------------------------
log "2/4 routes"
status() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
# What a wired-in route answers to an anonymous caller. 200 unless the route is gated,
# and then the gate's own code: a 403 proves it is routed just as well as a 200 does,
# while 404 still means it is not there. Listing the exception rather than relaxing the
# assertion to "not 404" keeps the proof exact -- and names, here in the file, which
# routes are expected to refuse, so the next person does not read a 403 as a regression.
#
# /api/v1/sync/status is gated as of 2026-12-27: it used to answer any caller with the
# queue -- object ids and the nodes they are bound for -- while /push, /export and
# /import on the same router each required ferrum:sync_operator. This table said 200,
# so the release gate caught the change here before a tag was cut.
anonymous_expects() {
  case "$1" in
    /api/v1/sync/status) echo 403 ;;
    *) echo 200 ;;
  esac
}
for path in "${ROUTES_200[@]}"; do
  code="$(status "$BASE$path")"
  want="$(anonymous_expects "$path")"
  [ "$code" = "$want" ] || fail "$path answered $code, expected $want"
done
for path in "${ROUTES_404[@]}"; do
  code="$(status "$BASE$path")"
  [ "$code" = "404" ] || fail "$path answered $code, expected 404 (not in profile $PROFILE)"
done

# --- 3. HelixTest -----------------------------------------------------------------------
upload() {
  curl -sf -F "file=@$1" "$BASE/api/v1/drs/ingest/file" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'
}

# HelixTest's DRS checks ask for `test-object-1`. Its seed script writes SQLite;
# this is the same object for Postgres (the ingest route assigns its own ids).
seed_test_object_postgres() {
  local fx="$HELIXTEST_DIR/helixtest/fixtures/edge/test-object-1.txt"
  local sha size
  sha="$(sha256sum "$fx" | cut -d' ' -f1)"
  size="$(wc -c <"$fx" | tr -d '[:space:]')"
  install -d "$TMP/objects/drs"
  cp "$fx" "$TMP/objects/drs/test-object-1"
  psql "$PROFILE_DATABASE_URL" -v ON_ERROR_STOP=1 -q <<SQL
INSERT INTO drs_objects (id, name, description, size, mime_type, is_bundle, aliases)
VALUES ('test-object-1', 'HelixTest synthetic object', 'Synthetic bytes for DRS id test-object-1.',
        ${size}, 'text/plain', false, '[]'::jsonb);
INSERT INTO drs_checksums (object_id, type, checksum) VALUES ('test-object-1', 'sha256', '${sha}');
INSERT INTO drs_access_methods (object_id, type, access_id, access_url, headers)
VALUES ('test-object-1', 'https', 'access-test-object-1',
        '{"url":"${BASE}/api/v1/drs/objects/test-object-1/stream"}'::jsonb, '[]'::jsonb);
INSERT INTO storage_references (object_id, storage_backend, storage_key, is_encrypted)
VALUES ('test-object-1', 'local', 'drs/test-object-1', false);
SQL
}

beacon_has_1000() {
  local query='{"meta":{"apiVersion":"2.0"},"query":{"requestParameters":{"referenceName":"1","start":1000,"referenceBases":"A","alternateBases":"T"},"requestedGranularity":"boolean"}}'
  curl -sf -X POST -H 'content-type: application/json' -d "$query" \
    "$BASE/ga4gh/beacon/v2/g_variants" \
    | python3 -c 'import json,sys; sys.exit(0 if json.load(sys.stdin)["responseSummary"]["exists"] else 1)'
}
if [ "$PROFILE" = beacon ]; then
  beacon_has_1000 || { tail -50 "$TMP/gateway.log" >&2; fail "indexed variant 1:1000 A>T not found"; }
fi

helixtest() {
  (cd "$HELIXTEST_DIR" && cargo run --locked --bin helixtest --release -- "$@" --fail-level 2) \
    || { tail -50 "$TMP/gateway.log" >&2; fail "HelixTest $PROFILE"; }
}

if [ -n "${HELIXTEST_DIR:-}" ] && [ "$HAS_DRS" = 0 ]; then
  case "$PROFILE" in
    trs)
      curl -sf -H 'content-type: application/json' -d '{"name":"ci-profile-echo","description":"Profile trs CI tool","workflow_type":"NFL","workflow_type_version":"24.10","workflow_content":"process echo { output: stdout\n script: \"echo hello\" }\nworkflow { echo() }\n"}' \
        "$BASE/api/v1/trs/internal/register" >/dev/null || fail "register a TRS tool"
      log "3/4 HelixTest TRS"
      TRS_URL="$BASE/ga4gh/trs/v2" helixtest --all --mode ferrum --only trs
      ;;
    wes)
      log "3/4 HelixTest WES (NON-PILOT: HelixTest stubs)"
      WES_URL="$BASE/ga4gh/wes/v1" helixtest --all --mode ferrum --only wes
      ;;
    tes)
      log "3/4 HelixTest TES (NON-PILOT: TES noop, HelixTest stubs)"
      TES_URL="$BASE/ga4gh/tes/v1" helixtest --all --mode ferrum --only tes
      ;;
    beacon)
      log "3/4 HelixTest Beacon"
      BEACON_URL="$BASE/ga4gh/beacon/v2" helixtest --all --mode ferrum --only beacon
      ;;
  esac
elif [ -n "${HELIXTEST_DIR:-}" ]; then
  log "3/4 HelixTest: seed test-object-1"
  if [ "$USES_POSTGRES" = 1 ]; then
    seed_test_object_postgres || fail "seed test-object-1 (Postgres)"
  else
    # The SQLite seed writes while the gateway is stopped.
    stop_gateway
    FERRUM_SQLITE_PATH="$TMP/ferrum.db" FERRUM_OBJECTS_DIR="$TMP/objects" GATEWAY_BASE="$BASE" \
      bash "$HELIXTEST_DIR/helixtest/fixtures/edge/seed-drs-test-object.sh" >&2 \
      || fail "seed test-object-1"
    start_gateway
  fi
  code="$(status "$BASE/ga4gh/drs/v1/objects/test-object-1")"
  [ "$code" = "200" ] || fail "fixture test-object-1 answered $code"

  case "$PROFILE" in
    drs)
      log "3/4 HelixTest DRS (profile ga4gh-drs)"
      (
        cd "$HELIXTEST_DIR"
        DRS_URL="$BASE/ga4gh/drs/v1" \
          cargo run --locked --bin helixtest --release -- --all --profile ga4gh-drs --fail-level 2
      ) || { tail -50 "$TMP/gateway.log" >&2; fail "HelixTest DRS"; }
      ;;
    edge)
      # Through the public ingest route, as a user would: the VCF is indexed into
      # Beacon by the DRS x Beacon hook, htsget finds the .bai/.tbi by name.
      # HelixTest asks Beacon for 1:1000 A>T and htsget for regions on chr1.
      FX="$ROOT/profiles/edge/fixtures"
      reads_id="$(upload "$FX/edge-reads.bam")" || fail "upload edge-reads.bam"
      upload "$FX/edge-reads.bam.bai" >/dev/null || fail "upload edge-reads.bam.bai"
      variants_id="$(upload "$FX/edge-variants.vcf.gz")" || fail "upload edge-variants.vcf.gz"
      upload "$FX/edge-variants.vcf.gz.tbi" >/dev/null || fail "upload edge-variants.vcf.gz.tbi"
      query='{"meta":{"apiVersion":"2.0"},"query":{"requestParameters":{"referenceName":"1","start":1000,"referenceBases":"A","alternateBases":"T"},"requestedGranularity":"boolean"}}'
      indexed=""
      for _ in $(seq 1 60); do
        if curl -sf -X POST -H 'content-type: application/json' -d "$query" \
          "$BASE/ga4gh/beacon/v2/g_variants" \
          | python3 -c 'import json,sys; sys.exit(0 if json.load(sys.stdin)["responseSummary"]["exists"] else 1)'; then
          indexed=1
          break
        fi
        sleep 0.5
      done
      [ -n "$indexed" ] || { tail -50 "$TMP/gateway.log" >&2; fail "uploaded VCF was not indexed into Beacon"; }
      log "3/4 HelixTest edge (DRS, Beacon, htsget)"
      (
        cd "$HELIXTEST_DIR"
        DRS_URL="$BASE/ga4gh/drs/v1" BEACON_URL="$BASE/ga4gh/beacon/v2" \
          HTSGET_URL="$BASE/ga4gh/htsget/v1" \
          HTSGET_READS_OBJECT_ID="$reads_id" HTSGET_VARIANTS_OBJECT_ID="$variants_id" \
          cargo run --locked --bin helixtest --release -- --all --profile edge --fail-level 2
      ) || { tail -50 "$TMP/gateway.log" >&2; fail "HelixTest edge"; }
      ;;
    compute)
      # TRS lists at least one tool; WES registers its runs there too.
      curl -sf -H 'content-type: application/json' -d '{"name":"ci-profile-echo","description":"Profile compute CI tool","workflow_type":"NFL","workflow_type_version":"24.10","workflow_content":"process echo { output: stdout\n script: \"echo hello\" }\nworkflow { echo() }\n"}' \
        "$BASE/api/v1/trs/internal/register" >/dev/null || fail "register a TRS tool"
      log "3/4 HelixTest DRS, WES, TES, TRS (NON-PILOT: TES noop, HelixTest stubs)"
      (
        cd "$HELIXTEST_DIR"
        DRS_URL="$BASE/ga4gh/drs/v1" WES_URL="$BASE/ga4gh/wes/v1" \
          TES_URL="$BASE/ga4gh/tes/v1" TRS_URL="$BASE/ga4gh/trs/v2" \
          cargo run --locked --bin helixtest --release -- --all --mode ferrum \
          --only drs --only wes --only tes --only trs --fail-level 2
      ) || { tail -50 "$TMP/gateway.log" >&2; fail "HelixTest compute"; }
      ;;
    htsget)
      FX="$ROOT/profiles/edge/fixtures"
      reads_id="$(upload "$FX/edge-reads.bam")" || fail "upload edge-reads.bam"
      upload "$FX/edge-reads.bam.bai" >/dev/null || fail "upload edge-reads.bam.bai"
      variants_id="$(upload "$FX/edge-variants.vcf.gz")" || fail "upload edge-variants.vcf.gz"
      upload "$FX/edge-variants.vcf.gz.tbi" >/dev/null || fail "upload edge-variants.vcf.gz.tbi"
      log "3/4 HelixTest DRS, htsget"
      DRS_URL="$BASE/ga4gh/drs/v1" HTSGET_URL="$BASE/ga4gh/htsget/v1" \
        HTSGET_READS_OBJECT_ID="$reads_id" HTSGET_VARIANTS_OBJECT_ID="$variants_id" \
        helixtest --all --mode ferrum --only drs --only htsget
      ;;
  esac
else
  log "3/4 HelixTest skipped (HELIXTEST_DIR not set)"
fi

# --- 4. streaming memory --------------------------------------------------------------
if [ "$HAS_DRS" = 0 ]; then
  log "4/4 streaming memory skipped (no DRS in profile $PROFILE)"
  log "OK (cargo tree, routes${HELIXTEST_DIR:+, HelixTest})"
  exit 0
fi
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

# --- 5. compute: WES runs Nextflow itself ------------------------------------------
local_run=""
if [ "$PROFILE" = compute ]; then
  if command -v nextflow >/dev/null 2>&1; then
    log "+ WES local executor (nextflow $(nextflow -version 2>/dev/null | awk '/version/ {print $2; exit}'))"
    stop_gateway
    WES_LOCAL=1 start_gateway
    # Workflows run inside the gateway's container: only allowed sources.
    for bad in "https://example.org/x.nf" "file://$ROOT/profiles/compute/fixtures/../../../etc/x.nf"; do
      code="$(curl -s -o /dev/null -w '%{http_code}' -F "workflow_url=$bad" -F workflow_type=NFL \
        -F workflow_type_version=24.10 "$BASE/ga4gh/wes/v1/runs")"
      [ "$code" = 400 ] || fail "workflow_url $bad answered $code, expected 400 (allowlist)"
    done
    # Nextflow runs a nextflow.config in its launch directory as code, so an attached one
    # would get around the allowlist.
    printf 'new File("%s").text = "ran"\n' "$TMP/attached-config-ran" >"$TMP/nextflow.config"
    code="$(curl -s -o /dev/null -w '%{http_code}' \
      -F "workflow_url=file://$ROOT/profiles/compute/fixtures/hello.nf" \
      -F "workflow_attachment=@$TMP/nextflow.config;filename=nextflow.config" \
      -F workflow_type=NFL -F workflow_type_version=24.10 "$BASE/ga4gh/wes/v1/runs")"
    [ "$code" = 400 ] || fail "attached nextflow.config answered $code, expected 400 (allowlist)"
    [ ! -e "$TMP/attached-config-ran" ] || fail "attached nextflow.config was run"
    word="ferrum-$RANDOM"
    printf 'attached-%s\n' "$RANDOM" >"$TMP/attached.txt"
    attached="$(cat "$TMP/attached.txt")"
    run_id="$(curl -sf -F "workflow_url=file://$ROOT/profiles/compute/fixtures/hello.nf" \
      -F "workflow_attachment=@$TMP/attached.txt;filename=attached.txt" \
      -F workflow_type=NFL -F workflow_type_version=24.10 \
      -F "workflow_params={\"word\":\"$word\"}" "$BASE/ga4gh/wes/v1/runs" \
      | python3 -c 'import json,sys; print(json.load(sys.stdin)["run_id"])')" \
      || fail "POST /runs (local executor)"
    state=""
    for _ in $(seq 1 90); do
      state="$(curl -sf "$BASE/ga4gh/wes/v1/runs/$run_id/status" \
        | python3 -c 'import json,sys; print(json.load(sys.stdin)["state"])')"
      case "$state" in COMPLETE | EXECUTOR_ERROR | SYSTEM_ERROR | CANCELED) break ;; esac
      sleep 2
    done
    if [ "$state" != COMPLETE ]; then
      tail -30 "$TMP/gateway.log" >&2
      for f in stdout.txt stderr.txt .nextflow.log; do
        [ -f "$TMP/wes-runs/$run_id/$f" ] && { echo "--- $f" >&2; tail -40 "$TMP/wes-runs/$run_id/$f" >&2; }
      done
      fail "local Nextflow run ended $state"
    fi
    got="$(cat "$TMP"/wes-runs/"$run_id"/work/*/*/greeting.txt 2>/dev/null || true)"
    [ "$got" = "hello $word $attached" ] \
      || fail "local Nextflow run wrote '$got', want 'hello $word $attached' (params or attachment missing)"
    log "local Nextflow run $run_id: $got"
    local_run=", local Nextflow run"
  else
    log "+ WES local executor skipped (nextflow not on PATH)"
  fi
fi

log "OK (cargo tree, routes, ${HELIXTEST_DIR:+HelixTest, }${STREAM_MIB} MiB streaming${local_run})"
