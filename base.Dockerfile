# syntax=docker/dockerfile:1.7
ARG NODE_VERSION=26.13.1
ARG RUST_VERSION=1.99.1
FROM node:${NODE_VERSION}-alpine3.24 AS node
FROM rust:${RUST_VERSION}-alpine3.24 AS rust

FROM alpine:3.24.4
# The upstream tags select the musl toolchains. This stage owns the OS version.
COPY --from=node /usr/local/ /usr/local/
COPY --from=rust /usr/local/cargo/ /usr/local/cargo/
COPY --from=rust /usr/local/rustup/ /usr/local/rustup/
ARG NODE_VERSION
ARG RUST_VERSION
ENV NODE_VERSION=${NODE_VERSION} RUST_VERSION=${RUST_VERSION} \
    RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

RUN addgroup -g 1000 node && adduser -u 1000 -G node -s /bin/sh -D node && \
    apk add --no-cache --upgrade build-base ca-certificates cmake jemalloc libstdc++ libtirpc-dev musl-dev ncurses-dev perl && \
    test -s /usr/lib/libjemalloc.so.2 && LD_PRELOAD=/usr/lib/libjemalloc.so.2 rustc --version && \
    cargo --version && test "$(node --version)" = "v$NODE_VERSION" && npm --version
