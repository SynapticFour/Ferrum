#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Everything together on this computer: the broker of ga4gh-infra, Ferrum, the viewer, and a person
# in a browser.
#   run.sh small                 invented genome, starts at a link; needs Postgres (DATABASE_URL)
#   run.sh cbioportal FOLDER     the same through a real cBioPortal; FOLDER is its
#                                cbioportal-docker-compose, config and data set up. Needs Docker.
# FERRUM_GATEWAY_BIN: built with --features external-auth. GA4GH_INFRA_BIN and its configuration
# GA4GH_INFRA_CONFIG: from ga4gh-infra's scripts/install.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"; mode=$1
work="${WORK:-$(mktemp -d)}"; mkdir -p "$work"/{broker2,page,out}
pids=(); trap 'kill "${pids[@]}" 2>/dev/null || true' EXIT
export no_proxy=127.0.0.1,localhost NO_PROXY=127.0.0.1,localhost
answers() { for _ in $(seq "${2:-60}"); do curl -fsS "$1" >/dev/null 2>&1 && return 0; sleep 2; done; echo "no answer: $1"; return 1; }

echo "== study and reads"
if [ "$mode" = small ]; then python3 "$here/test/make_study.py" "$work" --small; else python3 "$here/test/make_study.py" "$work"; fi

echo "== the page"
cp "$here"/viewer/{index.html,viewer.js,cbioportal-links.js} node_modules/igv/dist/igv.min.js "$work/page/"
genomes='{"GRCh37":"hg19"}'
if [ "$mode" = small ]; then
  cp "$work"/ref.fa* "$work/page/"
  genomes='{"GRCh37":{"id":"small","fastaURL":"ref.fa","indexURL":"ref.fa.fai"}}'
fi
echo "{\"ferrum\":\"http://127.0.0.1:18080\",\"login\":\"http://localhost:8180/login\",\"genomes\":$genomes}" >"$work/page/config.json"
(cd "$work/page" && exec python3 -m http.server 8095 >/dev/null 2>&1) & pids+=($!)

echo "== broker, and a second one that Ferrum trusts, for the data manager"
# shellcheck disable=SC1091
source "$GA4GH_INFRA_CONFIG/env"
"$GA4GH_INFRA_BIN" all-in-one --africa --config "$GA4GH_INFRA_CONFIG/all-in-one.toml" >"$work/broker.log" 2>&1 & pids+=($!)
manager="$(python3 "$here/test/manager_token.py" "$work/broker2")"
(cd "$work/broker2" && exec python3 -m http.server 8777 >/dev/null 2>&1) & pids+=($!)
answers http://localhost:8180/service-info

echo "== Ferrum"
cat >"$work/ferrum.toml" <<X
bind = "127.0.0.1:18080"
[auth]
mode = "external"
require_auth = true
issuer = "http://localhost:8180"
jwks_url = "http://localhost:8180/jwks.json"
trusted_issuers = [{ issuer = "http://127.0.0.1:8777", jwks_url = "http://127.0.0.1:8777/jwks.json" }]
[database]
driver = "postgres"
url = "$DATABASE_URL"
run_migrations = true
[storage]
backend = "local"
base_path = "$work/objects"
[security]
allowed_origins = ["http://localhost:8095"]
X
RUST_LOG=info FERRUM_CONFIG="$work/ferrum.toml" FERRUM_PUBLIC_BASE_URL=http://127.0.0.1:18080 \
  "$FERRUM_GATEWAY_BIN" >"$work/ferrum.log" 2>&1 & pids+=($!)
answers http://127.0.0.1:18080/health
python3 "$here/test/store_reads.py" http://127.0.0.1:18080 "$manager" "$work"
[ "$(head -c 8 "$(find "$work/objects" -type f -size +10k | head -1)")" = crypt4gh ] || { echo "FAIL: the reads are not encrypted"; exit 1; }

echo "== links into the study"
"$here/add_reads_links.py" --study "$work/study" --samples "$work/samples.tsv" --viewer http://localhost:8095/
start="$(grep -oE 'http://localhost:8095/[^)]*' "$work/study/data_mutations.txt" | head -1)"

if [ "$mode" = cbioportal ]; then
  echo "== cBioPortal"
  cd "$2"
  cp -r "$work/study" study/reads_demo
  echo '{"custom_js_urls":"http://localhost:8095/cbioportal-links.js"}' >study/frontend.json
  printf '\n%s\n' skin.mutation_table.namespace_column.show_by_default=true frontend.config=file:/study/frontend.json >>config/application.properties
  # Nothing but cBioPortal itself on this computer's ports: the broker uses 9000 too.
  printf 'services:\n  cbioportal-database:\n    ports: !reset []\n' >docker-compose.override.yml
  docker compose up -d --quiet-pull
  answers http://localhost:8080/api/health 300 || { docker compose ps -a; docker compose logs --tail 60; exit 1; }
  docker compose exec -T cbioportal metaImport.py -u http://cbioportal:8080 -s study/reads_demo/ -o
  docker compose restart cbioportal
  answers http://localhost:8080/api/studies/reads_demo 150
  curl -fsS "http://localhost:8080/api/molecular-profiles/reads_demo_mutations/mutations?sampleListId=reads_demo_all&projection=DETAILED" | python3 -m json.tool | grep -i -A3 namespace | head -12
  cd - >/dev/null
  start="http://localhost:8080/patient?studyId=reads_demo&caseId=P1"
fi

echo "== a person in a browser"
node "$here/test/look.mjs" "$start" "$work/out" "python3 $here/test/store_reads.py http://127.0.0.1:18080 $manager $work"
