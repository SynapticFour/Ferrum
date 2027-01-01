#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The first hour of somebody who installs Ferrum with install.sh, on an empty account:
# install, start, upload a file, stop, start again, read the file, remove the program.
#
#   ci-first-hour.sh edge|docker [path to install.sh]   (needs network)
set -euo pipefail
way="$1"
installer="$(cd "$(dirname "${2:-install.sh}")" && pwd)/$(basename "${2:-install.sh}")"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
HOME="$(mktemp -d)"
export HOME
cd "$HOME"
fail() { echo "FAIL: $*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*"; }
base=http://127.0.0.1:8080
answers() { for _ in $(seq 1 "$1"); do curl -fsS "$base/health" >/dev/null 2>&1 && return 0; sleep 2; done; return 1; }

step "install"
sh "$installer"
export PATH="$HOME/.ferrum/bin:$PATH"
ferrum --help >/dev/null || fail "ferrum is not on the PATH that the installer names"
# Releases up to v0.5.25 had neither --version nor a way to stop a demo without Docker,
# and their Docker demo had no working page and lost its data: there the files of this
# checkout are followed, with the released program.
old=no
if ! ferrum --version; then
  if [ "$way" = docker ]; then cp "$repo"/demo/*.yml "$repo"/demo/*.conf "$HOME/.ferrum/demo/"; else old=yes; fi
fi
stop() { if [ "$old" = yes ]; then pkill -f "ferrum demo start"; else ferrum demo stop; fi; }

start() {
  if [ "$way" = edge ]; then
    (ferrum demo start --edge >"$HOME/start.log" 2>&1 &)
  else
    ferrum demo start
  fi
  answers 90 || { cat "$HOME/start.log" 2>/dev/null; fail "no answer at $base/health"; }
}

step "start"
start
if [ "$old" = no ]; then ferrum demo status || fail "ferrum demo status"; fi
if [ "$way" = docker ]; then
  page() { curl -fsS http://127.0.0.1:8082/ 2>/dev/null | grep -qi "<html"; }
  for _ in $(seq 1 30); do page && break; sleep 2; done
  page || fail "no page at port 8082"
fi

step "a file goes in and comes back"
printf '>c\nACGTACGT\n' >probe.fasta
id="$(curl -fsS -F file=@probe.fasta "$base/api/v1/drs/ingest/file" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
curl -fsS "$base/api/v1/drs/objects/$id/stream" | cmp - probe.fasta || fail "the file is not the same"

step "stop, start again, the file is still there"
stop || fail "ferrum demo stop"
sleep 2
if curl -fsS -m 3 "$base/health" >/dev/null 2>&1; then fail "still answers after stop"; fi
start
curl -fsS "$base/api/v1/drs/objects/$id/stream" | cmp - probe.fasta || { [ "$way" = edge ] || docker logs --tail 40 demo-gateway-1; fail "the file is gone after a restart"; }
stop

step "remove the program, keep the data"
rm -r "$HOME/.ferrum/bin" "$HOME/.ferrum/demo"
[ "$way" != edge ] || ls "$HOME/.ferrum/objects-keys/node.sec" "$HOME/.ferrum/ferrum.db"
echo "first hour ($way) OK"
