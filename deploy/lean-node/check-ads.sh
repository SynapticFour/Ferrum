#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# N4: is this node's own ADS configured so that it will actually decide?
#
# The overlay docker-compose.ads.yml gives the lean node its own Access Decision
# Service. Two files then have to agree, and nothing at runtime says so: .env tells
# Ferrum which broker's passports to accept, ads.toml tells the ADS which broker's
# passports to decide about. When they disagree, the node accepts a researcher's
# passport and its own ADS then finds no grant for it -- a refusal that looks like a
# policy decision and is really a typo. This script refuses to let that deploy.
#
#   bash check-ads.sh                 # checks ./ads.toml against ./.env
#   ADS_TOML=... ENV_FILE=... bash check-ads.sh
#
# It reads files; it starts nothing and contacts nothing. Run it before every deploy
# of this overlay, and keep it in whatever runs your deploys.
#
# What it does NOT check: whether the broker is reachable, whether the key is the one
# the ADS has stored, or whether the grants in the database are the ones you meant.
# Those need a running node.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ADS_TOML="${ADS_TOML:-$here/ads.toml}"
ENV_FILE="${ENV_FILE:-$here/.env}"
problems=0

fail() {
  printf 'WRONG  %s\n' "$1" >&2
  problems=$((problems + 1))
}
ok() { printf 'ok     %s\n' "$1"; }

# A TOML value, by key, outside comments. Enough for this file; not a TOML parser.
# The `|| true` is not decoration: under `set -e` a grep that finds nothing would end
# the script right here, so a missing key would exit non-zero without ever printing
# which key was missing. An unexplained refusal is the one failure mode a checker must
# not have.
value_of() {
  sed -e 's/[[:space:]]*#.*$//' "$2" \
    | grep -E "^[[:space:]]*$1[[:space:]]*=" \
    | head -1 \
    | sed -E "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*//; s/^\"//; s/\"[[:space:]]*$//" || true
}

env_of() {
  sed -e 's/[[:space:]]*#.*$//' "$2" \
    | grep -E "^[[:space:]]*$1=" \
    | head -1 \
    | sed -E "s/^[[:space:]]*$1=//; s/^\"//; s/\"$//" || true
}

if [[ ! -f "$ADS_TOML" ]]; then
  printf 'WRONG  %s is missing. Copy ads.toml.example to ads.toml and fill in the marked lines.\n' \
    "$ADS_TOML" >&2
  exit 1
fi
ok "$ADS_TOML is there"

# 1. The placeholders. A file that still says institute.example was never edited, and
#    the node would announce a decision source that is not itself. Comments do not count:
#    the file explains itself with the same names.
if sed -e 's/^[[:space:]]*#.*$//; s/[[:space:]]#.*$//' "$ADS_TOML" | grep -q 'institute\.example'; then
  fail "$ADS_TOML still carries the example's placeholders (institute.example). Fill in external_url, the broker, and default_source_url."
else
  ok "no placeholders left in the config"
fi

# 2. SQLite under /data. Anywhere else is not writable by the image's user, and the
#    node fails at startup with a permission error that reads like a bug.
driver="$(value_of driver "$ADS_TOML")"
url="$(value_of url "$ADS_TOML")"
if [[ "$driver" != "sqlite" ]]; then
  fail "database driver is '${driver:-unset}', not sqlite. This profile has no Postgres; a node that wants one runs the full stack."
else
  ok "database driver is sqlite"
fi
if [[ "$url" != sqlite:///data/* ]]; then
  fail "database url is '${url:-unset}'. It must be a file under /data, the volume the image declares and the only path its unprivileged user may write."
else
  ok "the database file is under /data"
fi

# 3. The agreement that nothing else enforces.
if [[ -f "$ENV_FILE" ]]; then
  env_issuer="$(env_of BROKER_ISSUER "$ENV_FILE")"
  env_jwks="$(env_of BROKER_JWKS_URL "$ENV_FILE")"
  ads_issuer="$(value_of issuer "$ADS_TOML")"
  ads_jwks="$(value_of jwks_uri "$ADS_TOML")"
  if [[ -z "$ads_issuer" ]]; then
    fail "ads.toml names no broker. With no [[oidc.trusted_brokers]] every introspection answers inactive, so the node refuses everyone -- safely, and uselessly."
  elif [[ -z "$env_issuer" ]]; then
    fail "$ENV_FILE sets no BROKER_ISSUER, so there is nothing to compare the ADS against. The lean node needs it either way."
  elif [[ "$env_issuer" != "$ads_issuer" ]]; then
    fail "the node and its ADS trust different brokers. .env: $env_issuer / ads.toml: $ads_issuer. Every request would be accepted by the node and refused by its own ADS."
  else
    ok "the node and its ADS trust the same broker"
  fi
  if [[ -n "$ads_jwks" && -n "$env_jwks" && "$env_jwks" != "$ads_jwks" ]]; then
    fail "the keys are fetched from different places. .env: $env_jwks / ads.toml: $ads_jwks. One of the two will reject signatures the other accepts."
  elif [[ -n "$ads_jwks" && -n "$env_jwks" ]]; then
    ok "both fetch the broker's keys from the same place"
  fi
  domain="$(env_of NODE_DOMAIN "$ENV_FILE")"
  external="$(value_of external_url "$ADS_TOML")"
  if [[ -n "$domain" && -n "$external" && "$external" != *"$domain"* ]]; then
    fail "external_url ($external) does not name this node ($domain). It is published as the source of every decision, so it must be this node's address."
  elif [[ -n "$domain" && -n "$external" ]]; then
    ok "external_url names this node"
  fi
else
  fail "$ENV_FILE is missing, so the broker in ads.toml cannot be checked against the one the node accepts. Copy .env.example to .env first."
fi

# 4. The two secrets the overlay refuses to start without. Checked here as well, so the
#    answer arrives before a half-started stack rather than from compose.
for secret in ADS_DAC_API_KEY GA4GH_API_KEY_PEPPER; do
  present="${!secret:-}"
  if [[ -z "$present" && -f "$ENV_FILE" ]]; then
    present="$(env_of "$secret" "$ENV_FILE")"
  fi
  if [[ -z "$present" ]]; then
    fail "$secret is set neither in the environment nor in $ENV_FILE. The ADS and the node both need it, and it must be the same value."
  else
    ok "$secret is set"
  fi
done

if (( problems > 0 )); then
  printf '\n%d problem(s). The node would start and then refuse people for reasons nothing logs.\n' \
    "$problems" >&2
  exit 1
fi
printf '\nads: the node can decide about its own data.\n'
