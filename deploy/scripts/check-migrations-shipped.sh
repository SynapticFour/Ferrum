#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Every PostgreSQL migration directory in the repo must reach the init container, and
# the init script must apply it.
#
# Why this exists: the gateway runs with FERRUM_DATABASE__RUN_MIGRATIONS=false in the
# Docker stack, so deploy/Dockerfile.init is the only thing that migrates. When
# shared-migrations/ was added, the Dockerfile was not, so two migrations were never
# applied in any Docker deployment. Nothing failed at build or start time: the column
# was simply absent, and the first write answered HTTP 500 with no log line.
#
set -euo pipefail
# Runs from anywhere: ci-migrations.sh calls it from crates/.
cd "$(dirname "$0")/../.."

dockerfile="deploy/Dockerfile.init"
initscript="deploy/scripts/init-demo.sh"
compose="deploy/docker-compose.yml"
problems=0

say_wrong() {
  echo "  WRONG: $1" >&2
  problems=$((problems + 1))
}

echo "Checking that every migration directory reaches the init container..."

# Directories holding PostgreSQL *.up.sql, as the repo has them.
# Directories holding PostgreSQL *.up.sql. Two kinds are excluded, each for a reason
# that must stay true:
#   */sqlite            -- the SQLite dialect of a set whose PostgreSQL half is checked
#   crates/ferrum-embed -- the embedded SQLite schema, a portable subset for the
#                          standalone binary; the Docker stack runs PostgreSQL only
dirs="$(find crates -name '*.up.sql' -print0 2>/dev/null \
  | xargs -0 -n1 dirname 2>/dev/null \
  | grep -v '/sqlite$' \
  | grep -v '^crates/ferrum-embed/' \
  | sort -u || true)"

# The exclusion above is only sound while that schema really is SQLite-only. Judged by
# PostgreSQL-only syntax, not by the word "PostgreSQL": its header names ferrum-core's
# PostgreSQL migrations as the set it is a subset of.
pg_only="$(grep -rhoiE '\b(jsonb|serial|bigserial|timestamptz|gen_random_uuid|returning)\b' \
  crates/ferrum-embed/migrations/ 2>/dev/null | sort -u | tr '\n' ' ' || true)"
if [ -n "$pg_only" ]; then
  say_wrong "crates/ferrum-embed/migrations uses PostgreSQL-only syntax ($pg_only); it is excluded here as SQLite-only"
fi

if [ -z "$dirs" ]; then
  say_wrong "found no migration directories at all -- this check is looking in the wrong place"
fi

for dir in $dirs; do
  if grep -q "^COPY $dir " "$dockerfile"; then
    target="$(grep -m1 "^COPY $dir " "$dockerfile" | awk '{print $3}')"
    if grep -q -- "$target" "$initscript"; then
      echo "  ok: $dir -> $target, applied by $(basename "$initscript")"
    else
      say_wrong "$dir is copied to $target, but $initscript never applies $target"
    fi
  else
    say_wrong "$dir is not copied into the init image by $dockerfile -- its migrations will never be applied in Docker"
  fi
done

# The premise of all of the above: the gateway does not migrate in this stack. If that
# ever changes, this check is measuring the wrong owner and must be revisited.
if ! grep -q 'FERRUM_DATABASE__RUN_MIGRATIONS: "false"' "$compose"; then
  say_wrong "$compose no longer sets FERRUM_DATABASE__RUN_MIGRATIONS=false; this check assumes the init container owns migrations"
fi

if [ "$problems" -ne 0 ]; then
  echo "FAILED: $problems problem(s)" >&2
  exit 1
fi
echo "OK: every migration directory is shipped and applied."
