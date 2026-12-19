# Multi-stage: cargo-chef cache, release build (musl for static), distroless final (<20MB).
# Use for production/CI. For local demo use Dockerfile.gateway (debian-slim).
#
# Variants — see docs/IMAGE-VARIANTS.md:
#   docker build -f deploy/Dockerfile --build-arg FERRUM_VARIANT=edge -t ferrum:edge .
#   docker build -f deploy/Dockerfile --platform linux/arm64 --build-arg FERRUM_VARIANT=edge -t ferrum:edge .
#
# BuildKit: every ARG used in any FROM must be declared here *before* the first FROM
# (not only before the stage that uses it), or the runtime stage gets a blank image name.
# Tag: rust:1.100.0-bookworm
ARG RUST_BUILDER_IMAGE=rust:1.100.0-bookworm@sha256:ade39a710ef85f3506cffcfec3e8a24ba090badef1dff2fb798f71d878833fea
# Tag: debian:bookworm-slim
ARG DEBIAN_RUNTIME_IMAGE=debian:bookworm-slim@sha256:7c7b2c966bc9ee8cedfeef67e0e279108992c77681fa595db4a9d65c06ccc587
ARG FERRUM_GIT_SHA=unknown
ARG FERRUM_BUILD_PROFILE=demo
FROM ${RUST_BUILDER_IMAGE} AS builder
# No default here: a default value replaces the platform BuildKit sets, and the arm64
# image was built for x86_64 (v0.3.11). The legacy builder sets no TARGETARCH; the
# case below falls back to amd64 for it.
ARG TARGETARCH
ARG FERRUM_VARIANT=full
ARG FERRUM_GATEWAY_FEATURES=
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends \
    musl-tools libssl-dev pkg-config git \
    && rm -rf /var/lib/apt/lists/*

COPY deploy/scripts/gateway-build-flags.sh /tmp/gateway-build-flags.sh
RUN chmod +x /tmp/gateway-build-flags.sh \
    && case "${TARGETARCH:-amd64}" in \
         amd64|x86_64) echo x86_64-unknown-linux-musl >/tmp/musl-target ;; \
         arm64|aarch64) echo aarch64-unknown-linux-musl >/tmp/musl-target ;; \
         *) echo "unsupported TARGETARCH=${TARGETARCH}" >&2; exit 1 ;; \
       esac \
    && rustup target add "$(cat /tmp/musl-target)"

RUN cargo install --locked cargo-chef
COPY Cargo.toml Cargo.lock* ./
COPY crates ./crates
COPY tools ./tools
COPY third_party ./third_party
COPY deploy/scripts/clone-ga4gh-infra.sh /tmp/clone-ga4gh-infra.sh
ARG GA4GH_INFRA_REF=ga4gh-infra-v0.2.13
RUN chmod +x /tmp/clone-ga4gh-infra.sh && GA4GH_INFRA_REF="${GA4GH_INFRA_REF}" /tmp/clone-ga4gh-infra.sh /ga4gh-infra
RUN cargo chef prepare --recipe-path recipe.json

RUN EXTRA="$(FERRUM_VARIANT="${FERRUM_VARIANT}" FERRUM_GATEWAY_FEATURES="${FERRUM_GATEWAY_FEATURES}" /tmp/gateway-build-flags.sh)" \
    && MUSL_TARGET="$(cat /tmp/musl-target)" \
    && cargo chef cook --release --recipe-path recipe.json -p ferrum-gateway --target "${MUSL_TARGET}" ${EXTRA}

COPY . .
RUN EXTRA="$(FERRUM_VARIANT="${FERRUM_VARIANT}" FERRUM_GATEWAY_FEATURES="${FERRUM_GATEWAY_FEATURES}" /tmp/gateway-build-flags.sh)" \
    && MUSL_TARGET="$(cat /tmp/musl-target)" \
    && cargo build --locked --release -p ferrum-gateway --target "${MUSL_TARGET}" ${EXTRA} \
    && cp "/app/target/${MUSL_TARGET}/release/ferrum-gateway" /app/ferrum-gateway-bin \
    && mkdir -p /app/data-skel/objects

# Stage 3a: profile `compute` (ADR-043). WES runs workflows in this container
# (FERRUM_WES_EXECUTOR=local), so it needs a shell, a JRE and Nextflow; distroless
# cannot hold them. Same static gateway binary as the other variants. Built with
# `--target runtime-compute` (ghcr.yml does this for FERRUM_VARIANT=compute and wes).
# Nextflow is the self-contained `-dist` launcher: no download at run time.
# NEXTFLOW_SHA256 was computed from the release asset downloaded from GitHub.
FROM ${DEBIAN_RUNTIME_IMAGE} AS runtime-compute
ARG FERRUM_GIT_SHA=unknown
ARG FERRUM_BUILD_PROFILE=compute
ARG FERRUM_VARIANT=compute
ARG NEXTFLOW_VERSION=24.10.6
ARG NEXTFLOW_SHA256=12c1bd22b4385c3256f291f03b3d2406dbd3a9020a63d03b5bdf63dff6659fe4
RUN apt-get update \
    && apt-get install -y --no-install-recommends openjdk-17-jre-headless ca-certificates curl procps \
    && curl -fsSL -o /usr/local/bin/nextflow \
       "https://github.com/nextflow-io/nextflow/releases/download/v${NEXTFLOW_VERSION}/nextflow-${NEXTFLOW_VERSION}-dist" \
    && echo "${NEXTFLOW_SHA256}  /usr/local/bin/nextflow" | sha256sum -c - \
    && chmod 0755 /usr/local/bin/nextflow \
    && apt-get purge -y curl && apt-get autoremove -y \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 65532 nonroot \
    && useradd --uid 65532 --gid 65532 --create-home --home-dir /home/nonroot nonroot
WORKDIR /app
COPY --from=builder /app/ferrum-gateway-bin /app/ferrum-gateway
COPY --from=builder --chown=65532:65532 /app/data-skel /data
ENV FERRUM_BIND=0.0.0.0:8080 \
    FERRUM_BUILD__GIT_SHA=${FERRUM_GIT_SHA} \
    FERRUM_BUILD__PROFILE=${FERRUM_BUILD_PROFILE} \
    FERRUM_BUILD__VARIANT=${FERRUM_VARIANT} \
    FERRUM_WES_EXECUTOR=local \
    FERRUM_WES_WORK_DIR=/data/wes-runs \
    NXF_HOME=/data/nextflow \
    NXF_OFFLINE=true
USER 65532:65532
EXPOSE 8080
CMD ["/app/ferrum-gateway"]

# Stage 3: distroless static (no shell, minimal surface)
# Tag: gcr.io/distroless/static-debian12:nonroot
FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
ARG FERRUM_GIT_SHA=unknown
ARG FERRUM_BUILD_PROFILE=demo
ARG FERRUM_VARIANT=full
WORKDIR /app
COPY --from=builder /app/ferrum-gateway-bin /app/ferrum-gateway
# Empty /data owned by nonroot (65532): a named volume mounted here starts with these
# permissions, so SQLite and local object storage work without root or an init container.
COPY --from=builder --chown=65532:65532 /app/data-skel /data
ENV FERRUM_BIND=0.0.0.0:8080 \
    FERRUM_BUILD__GIT_SHA=${FERRUM_GIT_SHA} \
    FERRUM_BUILD__PROFILE=${FERRUM_BUILD_PROFILE} \
    FERRUM_BUILD__VARIANT=${FERRUM_VARIANT}
EXPOSE 8080
CMD ["/app/ferrum-gateway"]
