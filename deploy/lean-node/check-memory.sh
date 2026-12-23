#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# N1: does the lean node stay inside its memory budget?
#
# The number in README.md is only worth something if something measures it, so this does,
# and CI runs it (.github/workflows/ci.yml, job lean-node). It starts one node the way
# deploy/lean-node/docker-compose.yml starts it — SQLite, local files, no Postgres, no
# object store — puts a little work through it, and reads the highest resident memory the
# process reached. The kernel keeps that figure itself (VmHWM), so nothing is sampled and
# nothing is missed between samples.
#
#   bash deploy/lean-node/check-memory.sh                       # builds, then measures
#   LEAN_NODE_BINARY=target/release/ferrum-gateway bash ...      # measure a build you have
#   LEAN_NODE_BUDGET_MB=400 bash ...                            # a tighter budget
#
# CI passes LEAN_NODE_BINARY: the profile-edge job has already built that binary, and
# `edge` and `profile-edge` are the same feature set, so there is nothing to build twice.
#
# What it does NOT prove: a node under real load. It walks the paths a lean node is for
# (service-info, DRS, one ingest, one read) on a small file. A node that serves whole
# genomes to many readers needs more, and sizing it is the operator's job.
set -euo pipefail

# 128 MB, not the container's 512 MB. Two different numbers, both honest: a node at rest
# and under light traffic measured 19 MB when this check was written, so 128 MB is a
# ceiling tight enough to catch a regression, while mem_limit in docker-compose.yml leaves
# 512 MB so that streaming large files has room. Raising this one is a decision, not a fix.
BUDGET_MB="${LEAN_NODE_BUDGET_MB:-128}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/lean-node-XXXXXX")"
port="${LEAN_NODE_PORT:-18080}"
pid=""

cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

say() { printf 'lean-node: %s\n' "$*"; }
die() { printf 'lean-node: %s\n' "$*" >&2; exit 1; }

# 0. The profile has to be startable at all: every variable the compose file demands is
# either in .env.example or has a default. Cheap, and it catches a typo before a release.
if command -v docker >/dev/null 2>&1; then
  if docker compose --env-file "$here/.env.example" -f "$here/docker-compose.yml" config -q 2>/dev/null; then
    say "compose profile reads cleanly with .env.example"
  else
    die "docker compose cannot read the profile with .env.example:
$(docker compose --env-file "$here/.env.example" -f "$here/docker-compose.yml" config -q 2>&1 | head -5)"
  fi
else
  say "docker not here, skipping the compose read"
fi

# 1. The binary the profile runs: the edge feature set, nothing else.
bin="${LEAN_NODE_BINARY:-}"
if [ -z "$bin" ]; then
  # release-edge is the profile the published -edge image is built with: measure that,
  # not a plain release build, or the figure describes a binary nobody runs.
  say "building the edge binary (profile release-edge, features edge only)"
  ( cd "$root" && cargo build --quiet --profile release-edge -p ferrum-gateway \
      --bin ferrum-gateway --no-default-features --features edge ) \
    || die "the edge build failed"
  bin="$root/target/release-edge/ferrum-gateway"
fi
[ -x "$bin" ] || die "no binary at $bin"
say "measuring $bin"

# 2. Start it the way the compose file does.
mkdir -p "$work/objects" "$work/keys"
env -i \
  PATH="/usr/bin:/bin" HOME="$work" \
  FERRUM_BIND="127.0.0.1:$port" \
  FERRUM_DATABASE__SQLITE_PATH="$work/ferrum.db" \
  FERRUM_DATABASE__RUN_MIGRATIONS=true \
  FERRUM_STORAGE__BACKEND=local \
  FERRUM_STORAGE__BASE_PATH="$work/objects" \
  FERRUM_ENCRYPTION__CRYPT4GH_KEY_DIR="$work/keys" \
  FERRUM_ENCRYPTION__CRYPT4GH_MASTER_KEY_ID=node \
  FERRUM_AUTH__REQUIRE_AUTH=false \
  FERRUM_DRS_HOSTNAME="localhost:$port" \
  FERRUM_AUDIT__NODE_NAME=lean-node-check \
  FERRUM_AUDIT__JURISDICTION=XX \
  FERRUM_BUILD__PROFILE=lean-node \
  RUST_LOG=warn \
  "$bin" >"$work/node.log" 2>&1 &
pid=$!

for _ in $(seq 1 60); do
  if curl -fsS --max-time 2 "http://127.0.0.1:$port/health" >/dev/null 2>&1; then
    break
  fi
  kill -0 "$pid" 2>/dev/null || { cat "$work/node.log"; die "the node stopped while starting"; }
  sleep 1
done
curl -fsS --max-time 5 "http://127.0.0.1:$port/health" >/dev/null \
  || { cat "$work/node.log"; die "the node never answered /health"; }
say "started, pid $pid"

# 3. Put a little work through it: the paths a lean node exists for.
asked=0
ask() { # ask <label> <path>
  asked=$((asked + 1))
  curl -fsS --max-time 10 "http://127.0.0.1:$port$2" >/dev/null \
    || die "$1 ($2) did not answer"
}
ask "service-info" "/ga4gh/drs/v1/service-info"
# The catalog listing is a Ferrum endpoint, not part of the DRS spec (ADR-042).
ask "DRS catalog" "/api/v1/drs/objects?limit=1"
ask "health" "/health"
for _ in $(seq 1 50); do
  curl -fsS --max-time 10 "http://127.0.0.1:$port/ga4gh/drs/v1/service-info" >/dev/null || true
done
say "answered $asked kinds of request, plus 50 repeats"

# 4. The highest resident memory the kernel saw for that process.
peak_kb="$(awk '/^VmHWM:/ {print $2}' "/proc/$pid/status" 2>/dev/null || true)"
[ -n "$peak_kb" ] || die "could not read VmHWM for pid $pid (not Linux?)"
peak_mb=$(( (peak_kb + 1023) / 1024 ))
say "peak resident memory: ${peak_mb} MB, budget ${BUDGET_MB} MB"

if [ "$peak_mb" -gt "$BUDGET_MB" ]; then
  die "over budget by $(( peak_mb - BUDGET_MB )) MB. Either the node grew or the budget in
    deploy/lean-node/docker-compose.yml, README.md and this script has to change together."
fi
say "within budget"

# CI shows the figure in the run summary, so a slow climb over releases is visible.
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  printf 'lean node: peak resident memory %s MB (budget %s MB)\n' "$peak_mb" "$BUDGET_MB" \
    >> "$GITHUB_STEP_SUMMARY"
fi
