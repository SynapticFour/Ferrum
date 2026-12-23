#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# N4: does check-ads.sh catch the mistakes it exists for?
#
# A checker that passes everything is worse than no checker, because it is believed.
# Each case here builds a config pair in a temporary directory and asserts the verdict,
# including the one that matters most: a node and an ADS that trust different brokers.
#
#   bash deploy/lean-node/test-check-ads.sh
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
checker="$here/check-ads.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0

ISSUER="https://auth.za.example/realms/node"
JWKS="https://auth.za.example/realms/node/protocol/openid-connect/certs"

write_pair() { # $1 dir, $2 ads issuer, $3 ads jwks, $4 external_url, $5 db url, $6 driver
  mkdir -p "$1"
  cat > "$1/ads.toml" <<EOF
[server]
host = "0.0.0.0"
port = 8090
external_url = "$4"
environment = "production"
[database]
driver = "$6"
url = "$5"
auto_migrate = true
[oidc]
jwks_cache_ttl_seconds = 300
[[oidc.trusted_brokers]]
issuer = "$2"
jwks_uri = "$3"
[auth]
bootstrap_api_key_env = "ADS_DAC_API_KEY"
[visas]
default_source_url = "$4"
EOF
  cat > "$1/.env" <<EOF
NODE_DOMAIN=node.za.example
BROKER_ISSUER=$ISSUER
BROKER_JWKS_URL=$JWKS
ADS_DAC_API_KEY=a-key-that-is-set
GA4GH_API_KEY_PEPPER=a-pepper-that-is-set
EOF
}

good() { write_pair "$1" "$ISSUER" "$JWKS" "https://node.za.example" "sqlite:///data/ads.sqlite?mode=rwc" "sqlite"; }

check() { # $1 dir, $2 expected rc, $3 what, $4 expected text (optional)
  local out rc
  set +e
  out="$(cd "$1" && env -u ADS_DAC_API_KEY -u GA4GH_API_KEY_PEPPER \
    ADS_TOML="$1/ads.toml" ENV_FILE="$1/.env" bash "$checker" 2>&1)"
  rc=$?
  set -e
  if [[ "$rc" -ne "$2" ]]; then
    printf 'FAIL   %s: expected exit %s, got %s\n%s\n' "$3" "$2" "$rc" "$out" >&2
    failures=$((failures + 1))
    return
  fi
  if [[ -n "${4:-}" && "$out" != *"$4"* ]]; then
    printf 'FAIL   %s: exit was right but the message never said "%s"\n%s\n' "$3" "$4" "$out" >&2
    failures=$((failures + 1))
    return
  fi
  printf 'ok     %s\n' "$3"
}

# 1. A pair that agrees passes. Without this the rest proves nothing: a checker that
#    refuses everything would pass every negative case below.
good "$work/good"
check "$work/good" 0 "a configuration that agrees passes" "can decide about its own data"

# 2. The reason this script exists: different brokers, one typo, nothing in any log.
good "$work/drift"
sed -i 's|auth.za.example|auth.partner.example|' "$work/drift/ads.toml"
check "$work/drift" 1 "a node and an ADS that trust different brokers are refused" "trust different brokers"

# 3. Same issuer, keys fetched elsewhere: signatures accepted by one, rejected by the other.
good "$work/jwks"
sed -i "s|jwks_uri = \"$JWKS\"|jwks_uri = \"https://auth.partner.example/certs\"|" "$work/jwks/ads.toml"
check "$work/jwks" 1 "keys fetched from different places are refused" "different places"

# 4. No broker at all: the node refuses everyone, safely and uselessly.
good "$work/nobroker"
sed -i '/\[\[oidc.trusted_brokers\]\]/,+2d' "$work/nobroker/ads.toml"
check "$work/nobroker" 1 "a config naming no broker is refused" "answers inactive"

# 5. The database somewhere the image's user cannot write.
good "$work/path"
sed -i 's|sqlite:///data/ads.sqlite|sqlite:///var/lib/ga4gh/ads.sqlite|' "$work/path/ads.toml"
check "$work/path" 1 "a database outside /data is refused" "under /data"

# 6. Postgres: not this profile.
good "$work/pg"
sed -i 's|driver = "sqlite"|driver = "postgres"|' "$work/pg/ads.toml"
check "$work/pg" 1 "a postgres driver is refused" "no Postgres"

# 7. An unedited copy of the example.
good "$work/placeholder"
sed -i 's|https://node.za.example|https://node.institute.example|g' "$work/placeholder/ads.toml"
check "$work/placeholder" 1 "an unedited example is refused" "placeholders"

# 8. external_url pointing at some other node: every decision would claim the wrong source.
good "$work/external"
sed -i 's|external_url = "https://node.za.example"|external_url = "https://node.other.example"|' "$work/external/ads.toml"
check "$work/external" 1 "an external_url naming another node is refused" "does not name this node"

# 9. The secrets.
good "$work/secret"
sed -i '/^GA4GH_API_KEY_PEPPER=/d' "$work/secret/.env"
check "$work/secret" 1 "a missing pepper is refused" "GA4GH_API_KEY_PEPPER is set neither"

# 10. No .env at all: the agreement cannot be checked, which is itself the answer.
good "$work/noenv"
rm "$work/noenv/.env"
check "$work/noenv" 1 "a missing .env is refused" "cannot be checked"

# 11. No ads.toml: the overlay was never configured.
mkdir -p "$work/noads"
: > "$work/noads/.env"
check "$work/noads" 1 "a missing ads.toml is refused" "is missing"

if (( failures > 0 )); then
  printf '\n%d case(s) failed.\n' "$failures" >&2
  exit 1
fi
printf '\ncheck-ads: all cases behave.\n'
