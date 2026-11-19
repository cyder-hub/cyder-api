# syntax=docker/dockerfile:1.7

# 1.93.0-24.13.0-alpine3.23
FROM cyderhub/cyder-api-base@sha256:4c7089fa3bb10a31405f4dbb7773e54b4f37f3d4261afedc8487f013dd88a144 AS base
WORKDIR /work

# BuildKit retains Cargo dependencies and compiled targets across source changes.
FROM base AS rust-builder
ARG TARGETPLATFORM
ENV CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse
COPY Cargo.toml Cargo.lock ./
COPY server ./server
COPY crates ./crates
RUN --mount=type=cache,id=cyder-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=cyder-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=cyder-cargo-target-${TARGETPLATFORM}-release,target=/work/target,sharing=locked \
    cargo build --locked -p cyder-api --release --bin cyder-api && \
    mkdir -p /opt/cyder/bin && \
    cp /work/target/release/cyder-api /opt/cyder/bin/cyder-api

# Build the frontend independently so frontend-only changes do not invalidate
# the Rust binary layer, and backend-only changes keep the frontend layer hot.
FROM base AS frontend-builder
COPY front/package.json front/package-lock.json front/
RUN npm --prefix front ci
COPY front ./front
RUN npm --prefix front run build

# Final runtime image.
FROM alpine:3.23.5@sha256:fd791d74b68913cbb027c6546007b3f0d3bc45125f797758156952bc2d6daf40

RUN apk add --no-cache --upgrade \
        ca-certificates=20260611-r0 \
        libcrypto3=3.5.8-r0 \
        libssl3=3.5.8-r0 && \
    mkdir -p /data && \
    chmod 1777 /data

COPY --from=rust-builder --chmod=0755 /opt/cyder/bin/cyder-api /opt/cyder/bin/cyder-api
COPY --from=frontend-builder /work/front/dist /opt/cyder/public/
COPY --chmod=0444 config.example.yaml config.example.full.yaml /opt/cyder/
COPY --chmod=0755 docker-entrypoint /usr/local/bin/cyder-entrypoint

ENV CYDER_CONFIG_PATH=/data/cyder/config.yaml
WORKDIR /opt/cyder
EXPOSE 8000
USER 1000:1000

ENTRYPOINT ["/usr/local/bin/cyder-entrypoint"]
CMD ["/opt/cyder/bin/cyder-api"]
