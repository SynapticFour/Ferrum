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

# ADR-043 (1): ferrum-core holds only what every crate shares. A new module here needs
# an ADR entry; features across standards go into their own crate behind a core hook.
core_allowed="api_paths auth clock config db dialect disk durable error health hooks io migrate openapi organism pipeline pool provenance security ssrf timefmt types userinfo_visas"
core_mods="$(grep -E '^(pub )?mod [a-z_]+' crates/ferrum-core/src/lib.rs | sed -E 's/.*mod ([a-z_]+).*/\1/' | sort)"
extra=""
for m in $core_mods; do
  case " $core_allowed " in *" $m "*) ;; *) extra="$extra $m" ;; esac
done
if [ -n "$extra" ]; then
  echo "FAIL ferrum-core has modules outside ADR-043's list:$extra" >&2
  status=1
else
  echo "ok   ferrum-core modules: $(echo $core_mods | tr '\n' ' ')"
fi
exit $status
