#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# What an operator does, on an empty machine, in the order of the guides. Needs Docker.
#   ci-operator-guide.sh lean OLD_IMAGE NEW_IMAGE     deploy/lean-node/README.md, with an update
#   ci-operator-guide.sh eval                         make eval
#   ci-operator-guide.sh handbook OLD_TAG NEW_TAG     docs/customer-runbook.md, bundle, with an update;
#                                                     BUNDLES=folder takes bundles that lie there
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$(mktemp -d)"
fail() { echo "FAIL: $*" >&2; docker ps -a >&2; exit 1; }
step() { printf '\n== %s\n' "$*"; }
ready() { for _ in $(seq 1 60); do curl -fsSk "$1" >/dev/null 2>&1 && return 0; sleep 2; done; fail "no answer at $1"; }
status() { curl -sk -o /dev/null -w '%{http_code}' "$@"; }
printf '>c\nACGTACGT\n' >"$work/probe.fasta"
as() { [ -z "$1" ] || printf 'Authorization: Bearer %s' "$1"; } # an empty header is none to curl
put() { # put BASE TOKEN: uploads, prints the id
  curl -fsSk -H "$(as "$2")" -F file=@"$work/probe.fasta" "$1/api/v1/drs/ingest/file" |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])'
}
same() { # same BASE TOKEN ID
  curl -fsSk -H "$(as "$2")" "$1/api/v1/drs/objects/$3/stream" |
    cmp - "$work/probe.fasta" || fail "the file is not the same"
}

lean() {
  cd "$repo/deploy/lean-node"
  step "a broker of our own, for one researcher"
  python3 -m venv "$work/venv"
  "$work/venv/bin/pip" install -q 'pyjwt[crypto]'
  mkdir "$work/broker"
  cat >"$work/mint.py" <<'E'
import json, sys, time, uuid
import jwt
from cryptography.hazmat.primitives.asymmetric import rsa
key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
jwk = json.loads(jwt.algorithms.RSAAlgorithm.to_jwk(key.public_key())) | {"kid": "k1", "alg": "RS256", "use": "sig"}
open(sys.argv[1], "w").write(json.dumps({"keys": [jwk]}))
now = int(time.time())
who = {"iss": "http://broker:8000", "sub": "ada", "iat": now, "exp": now + 7200}
sign = lambda claims: jwt.encode(who | {"jti": str(uuid.uuid4())} | claims, key, "RS256", {"kid": "k1"})
visa = {"type": "AffiliationAndRole", "value": "ferrum:collector", "source": "http://broker:8000", "asserted": now, "by": "so"}
print(sign({"ga4gh_passport_v1": [sign({"ga4gh_visa_v1": visa})]}))
E
  token="$("$work/venv/bin/python" "$work/mint.py" "$work/broker/jwks.json")"
  step "cp .env.example .env, fill in, start with $1"
  cp .env.example .env
  for s in "FERRUM_IMAGE=$1" NODE_DOMAIN=localhost BROKER_ISSUER=http://broker:8000 \
    BROKER_JWKS_URL=http://broker:8000/jwks.json; do
    sed -i "s|^${s%%=*}=.*|$s|" .env
  done
  docker compose up -d
  docker run -d --name broker --network ferrum-lean-node_lean -v "$work/broker:/w:ro" -w /w \
    python:3-alpine python -m http.server 8000
  ready https://localhost/health
  curl -fsSk https://localhost/ga4gh/drs/v1/service-info; echo
  step "nobody without a token, and the researcher"
  code="$(status -F file=@"$work/probe.fasta" https://localhost/api/v1/drs/ingest/file)"
  case "$code" in 401 | 403) ;; *) fail "an upload without a token answers $code" ;; esac
  id="$(put https://localhost "$token")"
  same https://localhost "$token" "$id"
  ! docker compose logs ferrum | grep -F "refusing unverified visas" || fail "the node cannot verify a visa"
  step "backup as in the guide"
  docker compose stop ferrum
  docker run --rm -v ferrum-lean-node_node-data:/data -v "$work:/out" alpine tar czf /out/node.tar.gz -C /data .
  tar tzf "$work/node.tar.gz" >"$work/backup.txt"
  grep -q ferrum.db "$work/backup.txt" || fail "no database in the backup"
  grep -q keys/ "$work/backup.txt" || fail "no keys in the backup"
  docker compose start ferrum
  step "update to $2"
  sed -i "s|^FERRUM_IMAGE=.*|FERRUM_IMAGE=$2|" .env
  docker compose pull -q
  docker compose up -d
  ready https://localhost/health
  same https://localhost "$token" "$id"
  step "with its own decision service"
  sed -e 's|https://node.institute.example|https://localhost|' \
    -e 's|https://auth.institute.example/realms/node/protocol/openid-connect/certs|http://broker:8000/jwks.json|' \
    -e 's|https://auth.institute.example/realms/node|http://broker:8000|' \
    ads.toml.example >ads.toml
  printf 'ADS_DAC_API_KEY=%s\nGA4GH_API_KEY_PEPPER=%s\n' "$(openssl rand -hex 32)" "$(openssl rand -hex 32)" >>.env
  bash check-ads.sh
  docker compose -f docker-compose.yml -f docker-compose.ads.yml up -d
  ready https://localhost/health
  same https://localhost "$token" "$id"
}

eval_guide() {
  cd "$repo"
  step "make eval"
  make eval | tee "$work/eval.log"
  token="$(sed -n 's/.*export TEST_BEARER=//p' "$work/eval.log")"
  base=http://127.0.0.1:8080
  [ "$(status "$base/ga4gh/wes/v1/runs")" = 401 ] || fail "workflow runs without a token"
  [ "$(status -H "Authorization: Bearer $token" "$base/ga4gh/wes/v1/runs")" = 200 ] || fail "the printed token opens nothing"
  make down-eval
}

bundle() { # bundle TAG: unpack, import, start, as in the handbook; each version in its own folder
  mkdir "$work/$1"
  cd "$work/$1"
  if [ -n "${BUNDLES:-}" ]; then
    cp "$BUNDLES/ferrum-offline-$1.tar.gz" .
  else
    for f in "ferrum-offline-$1.tar.gz" SHA256SUMS.txt; do
      curl -fsSLO "https://github.com/SynapticFour/Ferrum/releases/download/$1/$f"
    done
    sha256sum -c --ignore-missing SHA256SUMS.txt
  fi
  tar xzf "ferrum-offline-$1.tar.gz"
  cd "ferrum-offline-$1"
  ./import.sh --bundle-dir .
  cp deploy/.env.example .env
  sed -i "s|^FERRUM_VERSION=.*|FERRUM_VERSION=$1|" .env
  sh install.sh --offline
}

handbook() {
  base=http://localhost:8080
  step "install $1 from its bundle"
  bundle "$1"
  curl -fsS "$base/health"; echo
  ready http://localhost:8082
  id="$(put "$base" "")"
  same "$base" "" "$id"
  step "update to $2"
  bundle "$2"
  docker ps | grep -F "ferrum-gateway:$2" || fail "it does not run $2"
  same "$base" "" "$id"
}

case "${1:-}" in
  lean) lean "$2" "$3" ;;
  eval) eval_guide ;;
  handbook) handbook "$2" "$3" ;;
  *) fail "unknown guide ${1:-}" ;;
esac
printf '\noperator guide (%s) OK\n' "$1"
