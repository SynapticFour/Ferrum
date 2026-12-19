#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Preflight for the local quickstart (deploy/docker-compose.yml, `make demo`).
#
# The quickstart publishes its ports on 127.0.0.1 by default. Setting
# FERRUM_PUBLISH_ADDR to another address exposes the stack to the network.
# In that case this script refuses to start unless authentication is on and
# none of the well-known development secrets is in use.
#
# Values come from the environment first, then from deploy/.env (the file
# Compose reads for this project).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ENV_FILE="${QUICKSTART_ENV_FILE:-$ROOT/deploy/.env}"

value() {
  local key="$1" default="$2" line
  if [[ -n "${!key+x}" ]]; then
    printf '%s' "${!key}"
    return
  fi
  if [[ -f "$ENV_FILE" ]]; then
    line="$(grep -E "^${key}=" "$ENV_FILE" | tail -n 1 || true)"
    if [[ -n "$line" ]]; then
      line="${line#*=}"
      line="${line%\"}"; line="${line#\"}"
      line="${line%\'}"; line="${line#\'}"
      printf '%s' "$line"
      return
    fi
  fi
  printf '%s' "$default"
}

addr="$(value FERRUM_PUBLISH_ADDR 127.0.0.1)"
case "$addr" in
  127.0.0.1 | localhost | ::1 | "[::1]")
    echo "quickstart-preflight: ports published on $addr only (local use)"
    exit 0
    ;;
esac

problems=()
auth="$(value FERRUM_AUTH__REQUIRE_AUTH false)"
if [[ "${auth,,}" != "true" ]]; then
  problems+=("FERRUM_AUTH__REQUIRE_AUTH is '$auth'; set it to true")
fi

check_secret() {
  local key="$1" dev="$2" current
  current="$(value "$key" "$dev")"
  if [[ "$current" == "$dev" ]]; then
    problems+=("$key uses the development default; set your own value")
  fi
}
check_secret POSTGRES_PASSWORD ferrum
check_secret S3_SECRET_KEY ferrumsecretkey123
check_secret KEYCLOAK_ADMIN_PASSWORD admin

if [[ "${#problems[@]}" -gt 0 ]]; then
  echo "quickstart-preflight: FERRUM_PUBLISH_ADDR=$addr exposes the stack beyond this machine." >&2
  for p in "${problems[@]}"; do
    echo "  - $p" >&2
  done
  echo "Refusing to start. Unset FERRUM_PUBLISH_ADDR for local use, or fix the items above (deploy/.env)." >&2
  exit 1
fi
echo "quickstart-preflight: ports published on $addr with authentication on and own secrets"
