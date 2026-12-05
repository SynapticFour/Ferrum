#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Ask Ferrum to re-wrap a Crypt4GH object for this client's public key.
# Decryption stays in crypt4gh (or any other Crypt4GH v1 tool).
# This script does not implement Crypt4GH and never reads the node private key.
set -euo pipefail

usage() {
  echo "usage: CRYPT4GH_PUBLIC_KEY_B64=... FERRUM_PASSPORT=... $0 BASE_URL OBJECT_ID ACCESS_ID -o FILE" >&2
  echo "BASE_URL is the Ferrum origin, for example https://ferrum.institution.edu" >&2
  exit 2
}

if [[ $# -ne 5 || "$4" != "-o" ]]; then
  usage
fi

base="${1%/}"
object_id="$2"
access_id="$3"
out="$5"
pubkey="${CRYPT4GH_PUBLIC_KEY_B64:-}"
passport="${FERRUM_PASSPORT:-${FERRUM_BEARER:-}}"

if [[ -z "$pubkey" || -z "$passport" ]]; then
  echo "Set CRYPT4GH_PUBLIC_KEY_B64 and FERRUM_PASSPORT." >&2
  exit 2
fi

tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT

access_url="${base}/ga4gh/drs/v1/objects/${object_id}/access/${access_id}"
curl --fail --silent --show-error \
  -H "Authorization: Bearer ${passport}" \
  -H "X-Crypt4GH-Public-Key: ${pubkey}" \
  "$access_url" \
  -o "$tmp"

# DRS access returns JSON. One follow. The header has to travel with that GET.
if [[ "$(head -c 1 "$tmp")" == "{" ]]; then
  next="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["url"])' "$tmp")"
  case "$next" in
    http://*|https://*) ;;
    *)
      echo "Access URL is not http(s)." >&2
      exit 1
      ;;
  esac
  curl --fail --silent --show-error \
    -H "Authorization: Bearer ${passport}" \
    -H "X-Crypt4GH-Public-Key: ${pubkey}" \
    "$next" \
    -o "$tmp"
fi

magic="$(head -c 8 "$tmp" || true)"
if [[ "$magic" != "crypt4gh" ]]; then
  echo "The server did not return a Crypt4GH file. Nothing was written." >&2
  echo "A plaintext /stream or a presigned node-key object looks like this. Image v0.3.16 has no download rewrap." >&2
  exit 1
fi

mv "$tmp" "$out"
trap - EXIT
echo "Wrote ${out}. Decrypt with: crypt4gh decrypt --sk /path/to/client.sec < ${out} > output" >&2
