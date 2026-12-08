#!/usr/bin/env sh
# SPDX-License-Identifier: Apache-2.0
# HTTP-only Edge smoke against a running gateway. Needs only sh, curl, dd, cmp
# (present in Termux and on CI hosts). Prints one line per check, exits non-zero
# on the first failed required check.
#
#   scripts/android/edge-e2e-http.sh http://127.0.0.1:18080 [bytes]
set -eu
BASE="${1:-http://127.0.0.1:18080}"
BYTES="${2:-20000000}"
W="$(mktemp -d "${TMPDIR:-/tmp}/ferrum-e2e.XXXXXX")"
trap 'rm -rf "$W"' EXIT INT TERM

code() { curl -s -o /dev/null -w "%{http_code}" "$BASE$1" || echo 000; }
need() { c="$(code "$1")"; printf '%-36s %s\n' "$1" "$c"; [ "$c" = "$2" ] || { echo "FAIL: $1 expected $2"; exit 1; }; }

need /health 200
need /ga4gh/drs/v1/service-info 200
need /ga4gh/beacon/v2/info 200
printf '%-36s %s (edge: WES not served)\n' /ga4gh/wes/v1/service-info "$(code /ga4gh/wes/v1/service-info)"

dd if=/dev/urandom of="$W/p.bin" bs=1000000 count=$((BYTES / 1000000)) 2>/dev/null
t0=$(date +%s)
resp="$(curl -s -F "file=@$W/p.bin;type=application/octet-stream" "$BASE/ga4gh/drs/v1/ingest/file")"
id="$(printf '%s' "$resp" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')"
[ -n "$id" ] || { echo "FAIL: ingest response without id: $resp"; exit 1; }
t1=$(date +%s)
curl -sf "$BASE/ga4gh/drs/v1/objects/$id/stream" -o "$W/d.bin"
t2=$(date +%s)
cmp -s "$W/p.bin" "$W/d.bin" || { echo "FAIL: streamed bytes differ"; exit 1; }
echo "DRS ingest -> stream byte-identical: OK ($((BYTES / 1000000)) MB, ingest ${t1}-${t0}s, stream ${t2}-${t1}s epoch)"
need "/ga4gh/drs/v1/objects/$id" 200
need /api/v1/sync/status 200
echo "EDGE_E2E_OK"
