#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# ADR-043 (3): migrations per crate after a frozen baseline.
#  1. The baseline (ferrum-core/migrations, ferrum-embed/migrations: everything up to
#     v0.5.3) is unchanged byte for byte: existing databases hold its checksums.
#  2. Crate migrations (<crate>/migrations/{postgres,sqlite}) and shared-table migrations
#     (ferrum-core/shared-migrations/{postgres,sqlite}) have versions after the baseline,
#     unique across sets, and each version exists for both dialects.
#  3. Every PostgreSQL set actually reaches a database: shipped into the init container
#     and applied by it. Points 1 and 2 passed for weeks on two sets that no Docker
#     deployment ever applied, because a well-formed migration that nothing runs is
#     indistinguishable from a correct one until the first write answers 500.
set -euo pipefail
cd "$(dirname "$0")/../../crates"

baseline_sha="f95b3fb85b9b2ab390e7c8bb1624ec63361019f72d2abc75f5e51dd7030bd7c0"
actual="$(find ferrum-core/migrations ferrum-embed/migrations -name '*.sql' | sort | xargs sha256sum | sha256sum | cut -d' ' -f1)"
status=0
if [ "$actual" != "$baseline_sha" ]; then
  echo "FAIL the migration baseline changed (ferrum-core/migrations or ferrum-embed/migrations)." >&2
  echo "     Add new migrations to the crate that owns the tables instead." >&2
  status=1
else
  echo "ok   baseline unchanged"
fi

baseline_last="$(grep -oE 'BASELINE_LAST_VERSION: i64 = [0-9]+' ferrum-core/src/migrate.rs | grep -oE '[0-9]+$')"
declare -A owner=()
count=0
for dir in */migrations/postgres */migrations/sqlite \
  ferrum-core/shared-migrations/postgres ferrum-core/shared-migrations/sqlite; do
  [ -d "$dir" ] || continue
  crate="${dir%/*}"
  for f in "$dir"/*.sql; do
    [ -e "$f" ] || continue
    v="$(basename "$f" | grep -oE '^[0-9]+')"
    if [ -z "$v" ] || [ "$v" -le "$baseline_last" ]; then
      echo "FAIL $f: version must be after the baseline ($baseline_last)" >&2; status=1; continue
    fi
    if [ -n "${owner[$v]:-}" ] && [ "${owner[$v]}" != "$crate" ]; then
      echo "FAIL version $v in $crate and ${owner[$v]}" >&2; status=1
    fi
    [ -n "${owner[$v]:-}" ] || count=$((count + 1))
    owner[$v]="$crate"
    other="postgres"; case "$dir" in */postgres) other="sqlite" ;; esac
    if ! ls "$crate/$other/${v}_"*.up.sql >/dev/null 2>&1 \
      && ! ls "$crate/$other/${v}_"*.sql >/dev/null 2>&1; then
      echo "FAIL $f has no $other migration with version $v" >&2; status=1
    fi
  done
done
echo "ok   crate and shared migrations: $count version(s) after $baseline_last"

# 3. Shipped and applied (see the script for what it checks and why).
if ! bash ../deploy/scripts/check-migrations-shipped.sh; then
  status=1
fi

exit "$status"
