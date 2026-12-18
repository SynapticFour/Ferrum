#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# ADR-043 (1): each GA4GH standard crate depends only on ferrum-core, plus storage and
# the Crypt4GH format crate. Features across standards plug in through core hooks.
set -euo pipefail
cd "$(dirname "$0")/../.."

allowed="ferrum-core ferrum-storage ferrum-crypt4gh"
status=0
for crate in ferrum-drs ferrum-beacon ferrum-htsget ferrum-wes ferrum-tes ferrum-trs; do
  deps="$(cargo tree --locked -q -p "$crate" -e normal --prefix none \
    | grep -oE '^ferrum-[a-z0-9-]+' | sort -u | grep -vx "$crate" || true)"
  bad=""
  for d in $deps; do
    case " $allowed " in *" $d "*) ;; *) bad="$bad $d" ;; esac
  done
  if [ -n "$bad" ]; then
    echo "FAIL $crate depends on:$bad (allowed: $allowed)" >&2
    status=1
  else
    echo "ok   $crate -> ${deps//$'\n'/ }"
  fi
done
exit $status
