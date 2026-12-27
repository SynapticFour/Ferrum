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
MB=$((BYTES / 1000000))

# One round trip: ingest (multipart field encrypt=$1 or the server default when
# empty), then /stream. Sets $id; prints seconds as measured by curl.
round_trip() {
  label="$1"; enc="$2"
  if [ -n "$enc" ]; then
    resp="$(curl -s -w '\n%{time_total}' -F "encrypt=$enc" -F "file=@$W/p.bin;type=application/octet-stream" "$BASE/api/v1/drs/ingest/file")"
  else
    resp="$(curl -s -w '\n%{time_total}' -F "file=@$W/p.bin;type=application/octet-stream" "$BASE/api/v1/drs/ingest/file")"
  fi
  t_in="$(printf '%s' "$resp" | tail -n 1)"
  body="$(printf '%s' "$resp" | sed '$d')"
  id="$(printf '%s' "$body" | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')"
  [ -n "$id" ] || { echo "FAIL: ingest ($label) response without id: $body"; exit 1; }
  t_out="$(curl -sf -w '%{time_total}' "$BASE/api/v1/drs/objects/$id/stream" -o "$W/d.bin")"
  cmp -s "$W/p.bin" "$W/d.bin" || { echo "FAIL: streamed bytes differ ($label)"; exit 1; }
  echo "DRS ingest -> stream byte-identical ($label): OK ($MB MB, ingest ${t_in} s, stream ${t_out} s)"
}

# Plaintext first, then the server default (Crypt4GH since ADR-041) last, so $id
# names the encrypted object for the checks below.
round_trip plaintext false
round_trip "default, crypt4gh" ""
size="$(curl -sf "$BASE/ga4gh/drs/v1/objects/$id" | sed -n 's/.*"size" *: *\([0-9]*\).*/\1/p')"
[ "$size" = "$((MB * 1000000))" ] || { echo "FAIL: DRS size $size, expected the plaintext size"; exit 1; }
need "/ga4gh/drs/v1/objects/$id" 200
# 403, not 200: the queue is operator surface as of 2026-12-27, and this call carries
# no claims. What it proves here is that the route is wired into the edge build at all
# -- a 404 would mean it is not -- and that the gate is on, which for an edge node
# sitting in a field deployment is the part worth proving.
need /api/v1/sync/status 403
echo "EDGE_E2E_OK"
