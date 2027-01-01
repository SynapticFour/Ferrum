#!/usr/bin/env bash
# Check every signed run record under docs/evidence on your own computer.
#   pip install helios-audit
#   ./tools/check-records.sh [folder]
# A record is a JSON file next to the public key it was signed with (helios.pub).
set -u
cd "${1:-$(dirname "$0")/../docs/evidence}" || exit 2
command -v helios >/dev/null || { echo "helios is missing: pip install helios-audit"; exit 2; }
good=0 bad=0
while IFS= read -r key; do
  dir=$(dirname "$key")
  for record in "$dir"/*.json; do
    if helios verify "$record" --keys "$dir" >/dev/null 2>&1; then
      good=$((good + 1))
    else
      bad=$((bad + 1))
      echo "NOT VALID: $record"
    fi
  done
done < <(find . -name helios.pub | sort)
echo "$good records valid, $bad not valid"
[ "$bad" -eq 0 ] && [ "$good" -gt 0 ]
