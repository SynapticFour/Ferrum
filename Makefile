# Ferrum – local demo and dev targets
# Run from repo root.
# Compose: prefer `docker compose` plugin, else standalone `docker-compose` (see deploy/scripts/compose-cmd.sh).

COMPOSE_FILE := deploy/docker-compose.yml
COMPOSE_BIN := $(shell bash deploy/scripts/compose-cmd.sh 2>/dev/null || echo "docker-compose")
COMPOSE := $(COMPOSE_BIN) -f $(COMPOSE_FILE)
GA4GH_INFRA_SRC ?= $(abspath ../ga4gh-infra)
export GA4GH_INFRA_SRC
export FERRUM_GIT_SHA ?= $(shell git rev-parse --short HEAD 2>/dev/null || echo unknown)
COMPOSE_PILOT := $(COMPOSE_BIN) -f deploy/docker-compose.yml -f deploy/docker-compose.ga4gh-infra.yml -f deploy/docker-compose.pilot.yml
COMPOSE_PILOT_CLOUD := $(COMPOSE_BIN) -f deploy/docker-compose.yml -f deploy/docker-compose.pilot-cloud.yml
# Third-party images used by deploy/docker-compose.yml. `up --pull never` keeps Ferrum/ga4gh-infra
# local --build; these still have to exist in the daemon (CI runners start empty).
PILOT_BASE_IMAGES := postgres:16-alpine@sha256:721873c34ceb9f8d8fc265984940dc982404c105f19ad51be9fdc5970a6080ea chrislusf/seaweedfs:3.80@sha256:1055999e08eed1789b0ae45d235126e4495e23d3fb9d6396293fd42539b1ae6a keycloak/keycloak:26.0@sha256:09a381c715ab0b111835b70f2905955274843a219c6f27efb348e4d9f4086858 nginx:alpine@sha256:df221db836e1754089190208cee7eeda94f233197056426eda74a43ab1abeac2
# TES task containers call the gateway on host.docker.internal (the Docker bridge), so the
# TES stack publishes on all addresses unless FERRUM_PUBLISH_ADDR says otherwise.
COMPOSE_TES := FERRUM_PUBLISH_ADDR=$${FERRUM_PUBLISH_ADDR:-0.0.0.0} $(COMPOSE_BIN) -f deploy/docker-compose.yml -f deploy/docker-compose.tes.yml
FERRUM_WES_TES_WORK_HOST_PREFIX ?= $(CURDIR)/deploy/.wes-runs
export FERRUM_WES_TES_WORK_HOST_PREFIX
DOCKER_BIN ?= $(shell command -v docker 2>/dev/null || echo /usr/local/bin/docker)
export DOCKER_BIN

.PHONY: help up eval down-eval down destroy demo stop clean clean-all logs pull build rebuild rebuild-gateway edge laptop up-pilot up-pilot-local pull-pilot-base-images down-pilot down-pilot-local up-pilot-cloud down-pilot-cloud up-tes seed-pilot smoke-pilot verify-parity verify-release ui-parity ui-parity-fly ui-parity-tes ui-parity-pilot-cloud test-demo test-tes test-tes-full test-pilot test-pilot-local test-pilot-cloud test-federated test prove openapi openapi-check spdx-check

# Synaptic Four unified local lifecycle: up → down → destroy
help:
	@echo "Ferrum — local lifecycle (Synaptic Four GA4GH stack)"
	@echo ""
	@echo "  make eval      Auth-on clone path (HS256; no sibling infra)"
	@echo "  make up        Start demo stack (NON-PILOT, auth off; alias: make demo)"
	@echo "  make prove     Zero-risk proof: cargo test (no Docker); includes OpenAPI drift check"
	@echo "  make verify-release  Gate before a v* tag (fmt, clippy, tests, SPDX, cargo deny)"
	@echo "  make openapi   Regenerate docs/openapi/*.openapi.json from utoipa"
	@echo "  make up-tes    Demo stack + Docker-backed TES (real container runs)"
	@echo "  make seed-pilot  Optional: upload pilot BAM+VCF+ref bundle to S3 (stack must be running)"
	@echo "  make smoke-pilot Local smoke after up-tes (health, Crypt4GH, lineage, cohort, CWL + optional germline WES)"
	@echo "  make ui-parity-tes       API acceptance vs UI (read tier; stack must be up)"
	@echo "  make ui-parity-pilot-cloud  Same against up-pilot-cloud (needs FERRUM_PASSPORT_JWT)"
	@echo "  make ui-parity-fly       Same against Fly pilot (needs seed + Passport JWT)"
	@echo "  make test-tes    CI-style TES e2e (ingest, Crypt4GH round-trip, WES COMPLETE) — stack must be up"
	@echo "  make test-tes-full  test-tes + smoke-pilot with SMOKE_REQUIRE_COMPLETE=1"
	@echo "  make up-pilot  Local Ferrum + Fly ga4gh-infra/Keycloak AAI (default laptop pilot; Fly must be running)"
	@echo "  make up-pilot-local  Full local ga4gh-infra + mock-idp (offline/CI, no Fly)"
	@echo "  make up-pilot-cloud  Alias for make up-pilot"
	@echo "  make down      Stop stack; keep volumes"
	@echo "  make destroy   Stop stack; remove volumes and project images"
	@echo ""
	@echo "  make demo      Pull, build, start, wait for health"
	@echo "  make edge      Native single-binary Edge mode (no Docker)"
	@echo "  make laptop    Deprecated alias for make edge"
	@echo "  make logs      Tail compose logs"
	@echo "  make rebuild-gateway-tes  Rebuild gateway image when using make up-tes"
	@echo ""
	@echo "  Crypt4GH: make up / make up-tes generates node keys (crypt4gh-keys volume)."
	@echo "  Keep volumes with make down; make destroy wipes keys and object-store data."
	@echo "  Compose CLI: $(COMPOSE_BIN) (docker compose or docker-compose)"

up: demo

# Auth-on clone path (pilot.toml via compose overlay). Not make up.
eval:
	@chmod +x scripts/eval-up.sh
	@./scripts/eval-up.sh

down-eval:
	@# Compose reads the whole file also to stop it, and asks for the secret then too.
	FERRUM_AUTH__JWT_SECRET=not-used-to-stop $(COMPOSE_BIN) -f deploy/docker-compose.yml -f deploy/docker-compose.pilot-auth-ci.yml down

# Zero-risk product proof (CI workspace tests). Live stack: make up.
test:
	cargo test --locked --workspace --all-targets

prove: test
	$(MAKE) openapi-check
	$(MAKE) spdx-check
	@echo "Ferrum prove OK (OpenAPI + SPDX). Auth-on: make eval. NON-PILOT demo: make up"

verify-release:
	./scripts/verify-release.sh

# Committed implementation map (utoipa). GA4GH source of truth is each standard’s published OpenAPI (docs/GA4GH.md).
openapi:
	cargo run -p ferrum-openapi -- docs/openapi

openapi-check:
	cargo run -p ferrum-openapi -- --check docs/openapi

spdx-check:
	python3 scripts/spdx-rs.py . --license Apache-2.0 --check

# Demo + Docker TES: workflow engine images (pinned tags; amd64 on Apple Silicon).
TES_PLATFORM ?= linux/amd64
TES_IMAGES := \
	alpine:3.20 \
	quay.io/commonwl/cwltool:3.2.20260413085819 \
	nextflow/nextflow:24.10.3 \
	broadinstitute/cromwell:91 \
	broadinstitute/gatk:4.4.0.0 \
	snakemake/snakemake:v7.32.4

up-tes:
	@mkdir -p deploy/.wes-runs
	@echo "Pulling TES workflow images (platform=$(TES_PLATFORM))..."
	@for img in $(TES_IMAGES); do \
		docker pull --platform $(TES_PLATFORM) $$img || echo "WARN: could not pull $$img"; \
	done
	$(COMPOSE_TES) pull --ignore-buildable
	$(COMPOSE_TES) up -d --build
	@echo "Waiting for gateway (max 90s)..."
	@for i in $$(seq 1 45); do \
		curl -sf http://localhost:$${GATEWAY_PORT:-8080}/health >/dev/null && echo "Gateway OK" && break; \
		[ $$i -eq 45 ] && echo "Gateway did not become healthy. Check: $(COMPOSE_TES) logs ferrum-gateway" && exit 1; \
		sleep 2; \
	done
	@echo ""
	@echo "Ferrum demo + TES (Docker) is up:"
	@echo "  Gateway: http://localhost:$${GATEWAY_PORT:-8080}"
	@echo "  UI:      http://localhost:$${UI_PORT:-8082}"
	@echo "  TES:     FERRUM_TES_BACKEND=docker — submit a run and watch docker ps during RUNNING"
	@command -v open >/dev/null 2>&1 && open "http://localhost:$${UI_PORT:-8082}/" || true

seed-pilot:
	@bash scripts/seed-pilot-demo.sh

smoke-pilot:
	@bash scripts/smoke-pilot-local.sh

verify-parity:
	@bash scripts/verify-source-parity.sh

UI_PARITY_TIER ?= read
UI_PARITY_REPORT ?=

ui-parity:
	@bash scripts/ui-parity/ui-parity.sh --profile $(PROFILE) --tier $(UI_PARITY_TIER) $(if $(UI_PARITY_REPORT),--report $(UI_PARITY_REPORT),)

ui-parity-fly:
	@bash scripts/ui-parity/ui-parity.sh --profile fly --tier $(UI_PARITY_TIER) $(if $(UI_PARITY_REPORT),--report $(UI_PARITY_REPORT),)

ui-parity-tes:
	@bash scripts/ui-parity/ui-parity.sh --profile up-tes --tier $(UI_PARITY_TIER) $(if $(UI_PARITY_REPORT),--report $(UI_PARITY_REPORT),)

ui-parity-pilot-cloud:
	@bash scripts/ui-parity/ui-parity.sh --profile up-pilot-cloud --tier $(UI_PARITY_TIER) $(if $(UI_PARITY_REPORT),--report $(UI_PARITY_REPORT),)

# Default pilot: local Ferrum data plane + hosted AAI (Keycloak flow on laptop).
up-pilot: up-pilot-cloud

# Pull postgres/minio/keycloak/nginx so `up --pull never` does not die on an empty daemon.
pull-pilot-base-images:
	@for img in $(PILOT_BASE_IMAGES); do \
		echo "Pulling $$img"; \
		docker pull "$$img"; \
	done

# Full offline ga4gh stack (mock-idp). Use for CI or when Fly is unavailable.
up-pilot-local:
	@test -d "$(GA4GH_INFRA_SRC)" || (echo "GA4GH_INFRA_SRC not found: $(GA4GH_INFRA_SRC)" && exit 1)
	@$(MAKE) -C "$(GA4GH_INFRA_SRC)" prepare-secrets
	# Tagged ga4gh-infra-v0.2.3 chmod 600 on PEMs; visa-registry runs as uid 1000
	# and exits immediately if it cannot read /secrets/registry_rs256.pem.
	@chmod 644 "$(GA4GH_INFRA_SRC)/docker/secrets/"*.pem 2>/dev/null || true
	@$(MAKE) -C "$(GA4GH_INFRA_SRC)" prepare-vendor
	@echo "Building ga4gh-infra from $(GA4GH_INFRA_SRC) (local --build; GHCR :0.2.2 is optional)."
	@$(MAKE) pull-pilot-base-images
	$(COMPOSE_PILOT) up -d --build --pull never || (echo "up-pilot-local failed; visa-registry + aai-broker logs:"; $(COMPOSE_PILOT) logs visa-registry aai-broker mock-idp; docker logs deploy-aai-broker-1 2>/dev/null | tail -80; exit 1)
	@echo "Waiting for AAI broker (max 90s)..."
	@for i in $$(seq 1 45); do \
		curl -sf http://localhost:8180/service-info >/dev/null && echo "Broker OK" && break; \
		[ $$i -eq 45 ] && echo "Broker did not become healthy. Check: $(COMPOSE_PILOT) logs aai-broker" && exit 1; \
		sleep 2; \
	done
	@echo "Waiting for gateway (max 60s)..."
	@for i in $$(seq 1 30); do \
		curl -sf http://localhost:$${GATEWAY_PORT:-8080}/health >/dev/null && echo "Gateway OK" && break; \
		[ $$i -eq 30 ] && echo "Gateway did not become healthy. Check: $(COMPOSE_PILOT) logs ferrum-gateway" && exit 1; \
		sleep 2; \
	done
	@echo ""
	@echo "Ferrum pilot-local stack is up (mock-idp AAI, no Fly):"
	@echo "  Gateway:  http://localhost:$${GATEWAY_PORT:-8080}"
	@echo "  UI:       http://localhost:$${UI_PORT:-8082}/"
	@echo "  Broker:   http://localhost:8180/login/mock-idp (AAI sign-in for UI)"
	@command -v open >/dev/null 2>&1 && open "http://localhost:$${UI_PORT:-8082}/" || true

down-pilot: down-pilot-cloud

down-pilot-local:
	$(COMPOSE_PILOT) down

# Local Ferrum demo stack; auth via hosted ga4gh-infra + Keycloak (return_url localhost OK).
up-pilot-cloud:
	@test -d "$(GA4GH_INFRA_SRC)" || (echo "GA4GH_INFRA_SRC not found: $(GA4GH_INFRA_SRC)" && exit 1)
	@test -n "$${PILOT_CLOUD_GA4GH_URL}" || { echo "Set PILOT_CLOUD_GA4GH_URL to your hosted ga4gh-infra base URL"; exit 1; }
	@curl -sf "$${PILOT_CLOUD_GA4GH_URL}/service-info" >/dev/null \
	  || (echo "Hosted broker not reachable at $$PILOT_CLOUD_GA4GH_URL" && exit 1)
	$(COMPOSE_PILOT_CLOUD) pull
	$(COMPOSE_PILOT_CLOUD) up -d --build
	@echo "Waiting for gateway (max 90s)..."
	@for i in $$(seq 1 45); do \
		curl -sf http://localhost:$${GATEWAY_PORT:-8080}/health >/dev/null && echo "Gateway OK" && break; \
		[ $$i -eq 45 ] && echo "Gateway did not become healthy. Check: $(COMPOSE_PILOT_CLOUD) logs ferrum-gateway" && exit 1; \
		sleep 2; \
	done
	@test -n "$${PILOT_CLOUD_GA4GH_URL}" || { echo "Set PILOT_CLOUD_GA4GH_URL to your hosted ga4gh-infra base URL"; exit 1; }; \
	  GA4GH_URL="$${PILOT_CLOUD_GA4GH_URL}"; \
	  echo ""; \
	  echo "Ferrum hosted pilot is up (local data plane + remote AAI):"; \
	  echo "  UI:       http://localhost:$${UI_PORT:-8082}/"; \
	  echo "  Gateway:  http://localhost:$${GATEWAY_PORT:-8080}"; \
	  echo "  AAI:      $$GA4GH_URL/login/keycloak"; \
	  echo "  Sign in with the demo users from your hosted IdP (not stored in this repo)."; \
	  echo "  Smoke:    make test-pilot"; \
	  echo "  Offline mock-idp stack instead: make up-pilot-local"
	@command -v open >/dev/null 2>&1 && open "http://localhost:$${UI_PORT:-8082}/" || true

down-pilot-cloud:
	$(COMPOSE_PILOT_CLOUD) down

down: stop

destroy: clean-all

# Optimized single-binary Laptop Mode (native CPU when possible)
edge:
	./scripts/build-edge-native.sh --install

laptop:
	@echo "make laptop is deprecated; use make edge" >&2
	$(MAKE) edge

# Pi-class MinION chain: edge + watch-folder stubs + optional HelixTest ont (no USB/MinKNOW).
minion-chain:
	bash deploy/scripts/ci-minion-field-chain-e2e.sh

# Pull images, build, start stack. Wait for gateway and UI to be reachable; fail with hint if not.
# Init seeds demo data (workspace, DRS, TRS, Keycloak). Use demo-user when auth is disabled.
demo:
	bash deploy/scripts/quickstart-preflight.sh
	$(COMPOSE) pull --ignore-buildable
	$(COMPOSE) up -d --build
	@echo "Waiting for gateway (max 60s)..."
	@for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30; do \
		curl -sf http://localhost:$${GATEWAY_PORT:-8080}/health >/dev/null && echo "Gateway OK" && break; \
		[ $$i -eq 30 ] && echo "Gateway did not become healthy. Check: $(COMPOSE) logs ferrum-init ferrum-gateway" && exit 1; \
		sleep 2; \
	done
	@echo "Waiting for UI (max 30s)..."
	@for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do \
		curl -sf -o /dev/null http://localhost:$${UI_PORT:-8082}/ && echo "UI OK" && break; \
		[ $$i -eq 15 ] && echo "UI did not become reachable. Check: $(COMPOSE) logs ferrum-ui nginx" && exit 1; \
		sleep 2; \
	done
	@echo ""
	@echo "Ferrum demo is up:"
	@echo "  Gateway: http://localhost:$${GATEWAY_PORT:-8080}"
	@echo "  UI:      http://localhost:$${UI_PORT:-8082}"
	@command -v open >/dev/null 2>&1 && open "http://localhost:$${UI_PORT:-8082}" || true

# Stop all services
stop:
	$(COMPOSE) down

# Stop and remove volumes
clean: stop
	$(COMPOSE) down -v

# Full reset: stop, remove volumes, remove project images, prune build cache. Use before a completely fresh build.
clean-all: stop
	$(COMPOSE) down -v --remove-orphans
	-docker rmi -f ferrum-gateway:latest ferrum-ui:latest deploy-ferrum-init 2>/dev/null || true
	docker builder prune -f
	@echo "Clean complete. Run: make demo"

# Tail all logs
logs:
	$(COMPOSE) logs -f

# Build only (no start)
build:
	$(COMPOSE) build

# Force full rebuild of all images (no cache). Use after gateway/UI code changes.
rebuild:
	$(COMPOSE) build --no-cache
	@echo "Done. Start with: make demo"

# Force rebuild only gateway and UI (faster). Use when only Rust or frontend changed.
rebuild-gateway:
	$(COMPOSE) build --no-cache ferrum-gateway ferrum-ui
	@echo "Done. Restart with: $(COMPOSE) up -d"

# Rebuild gateway for TES stack (tes-docker feature + wes-runs volume defaults).
rebuild-gateway-tes:
	@mkdir -p deploy/.wes-runs
	$(COMPOSE_TES) build ferrum-gateway ferrum-ui
	$(COMPOSE_TES) up -d ferrum-gateway ferrum-ui nginx
	@echo "Done. Gateway + UI rebuilt with TES overlay."

# Pull only
pull:
	$(COMPOSE) pull --ignore-buildable

test-demo:
	chmod +x deploy/scripts/ci-docker-demo-e2e.sh
	./deploy/scripts/ci-docker-demo-e2e.sh

test-tes:
	chmod +x deploy/scripts/ci-docker-tes-e2e.sh deploy/scripts/ci-tes-pilot-e2e.sh
	./deploy/scripts/ci-docker-tes-e2e.sh

test-tes-full:
	./deploy/scripts/ci-tes-pilot-e2e.sh

test-pilot: test-pilot-cloud

test-pilot-local:
	chmod +x deploy/scripts/ci-pilot-aai-e2e.sh
	./deploy/scripts/ci-pilot-aai-e2e.sh

test-pilot-cloud:
	chmod +x deploy/scripts/ci-pilot-cloud-e2e.sh
	./deploy/scripts/ci-pilot-cloud-e2e.sh

test-federated:
	chmod +x deploy/scripts/ci-federated-e2e.sh
	./deploy/scripts/ci-federated-e2e.sh
