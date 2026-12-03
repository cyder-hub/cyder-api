# syntax=docker/dockerfile:1.7

# Use the Builder Base Image workflow summary when updating this pin.
FROM docker.io/cyderhub/cyder-api-base:build-46845012161-1@sha256:ade72416e750d6bd64e1d5f53063b0b514c5199713be4bfe054b839e3b654e84 AS base
WORKDIR /work

FROM base AS rust-tools
# The allocator applies to the musl-hosted build tools only.
ENV LD_PRELOAD=/usr/lib/libjemalloc.so.2
ENV CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse

FROM rust-tools AS rust-deps
COPY Cargo.toml Cargo.lock ./
COPY server/Cargo.toml server/
COPY crates/database/Cargo.toml crates/database/
COPY crates/domain/Cargo.toml crates/domain/
COPY crates/object-store/Cargo.toml crates/object-store/
COPY crates/transform/Cargo.toml crates/transform/

# Cargo resolves the production feature graph from the real manifests. Remove
# the empty workspace targets so source mtimes cannot make a stub look fresh.
# Snapshot the registry so an imported layer also supports frozen builds.
RUN --mount=type=cache,id=cyder-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    mkdir -p server/src && echo 'fn main() {}' > server/src/main.rs && \
    for crate in crates/*; do mkdir -p "$crate/src" && touch "$crate/src/lib.rs" || exit 1; done && \
    cargo build --locked --release -p cyder-api --bin cyder-api && \
    cargo clean --release -p cyder-api -p cyder-database -p cyder-domain -p cyder-object-store -p cyder-transform && \
    cp -a /usr/local/cargo/registry /opt/cargo-registry

# Ordinary layers carry dependency artifacts to a fresh GitHub runner. Keeping
# the real shared crates in this layer also makes server-only edits cheap.
FROM rust-deps AS rust-builder
COPY crates ./crates
RUN --mount=type=bind,from=rust-deps,source=/opt/cargo-registry,target=/usr/local/cargo/registry \
    cargo build --frozen --release -p cyder-api --bin cyder-api && \
    cargo clean --release -p cyder-api
COPY server ./server
RUN --mount=type=bind,from=rust-deps,source=/opt/cargo-registry,target=/usr/local/cargo/registry \
    cargo build --frozen --release -p cyder-api --bin cyder-api && \
    install -Dm755 target/release/cyder-api /opt/cyder/bin/cyder-api

FROM rust-builder AS stripped
RUN strip --strip-all /opt/cyder/bin/cyder-api

FROM rust-builder AS symbol-builder
RUN objcopy --only-keep-debug /opt/cyder/bin/cyder-api /tmp/cyder-api.symbols && \
    gzip -n -6 /tmp/cyder-api.symbols

FROM scratch AS symbols
COPY --from=symbol-builder /tmp/cyder-api.symbols.gz /cyder-api.symbols.gz

# Build the frontend independently so frontend-only changes do not invalidate
# the Rust binary layer, and backend-only changes keep the frontend layer hot.
FROM base AS frontend-builder
COPY front/package.json front/package-lock.json front/
RUN npm --prefix front ci
COPY front ./front
RUN npm --prefix front run build

# Final runtime image.
FROM alpine:3.24.4 AS runtime

RUN apk add --no-cache --upgrade \
        ca-certificates libcrypto3 libssl3 && \
    mkdir -p /data && \
    chmod 1777 /data

COPY --from=stripped --chmod=0755 /opt/cyder/bin/cyder-api /opt/cyder/bin/cyder-api
COPY --from=frontend-builder /work/front/dist /opt/cyder/public/
COPY --chmod=0444 config.example.yaml config.example.full.yaml /opt/cyder/
COPY --chmod=0755 docker-entrypoint /usr/local/bin/cyder-entrypoint

ENV CYDER_CONFIG_PATH=/data/cyder/config.yaml
WORKDIR /opt/cyder
EXPOSE 8000
USER 1000:1000

ENTRYPOINT ["/usr/local/bin/cyder-entrypoint"]
CMD ["/opt/cyder/bin/cyder-api"]
