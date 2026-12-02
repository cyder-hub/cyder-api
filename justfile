default: list

# Show available local shortcuts.
list:
	@just --list

# Serve Vite on the configured public port and proxy the private backend.
dev: install-front-deps
	node scripts/dev.mjs

# Run the backend dev server.
dev-backend:
	#!/usr/bin/env bash
	set -euo pipefail
	export CYDER_CONFIG_PATH="${CYDER_CONFIG_PATH:-{{justfile_directory()}}/config.yaml}"
	exec cargo run -p cyder-api

# Ensure frontend deps and run the Vite dev server.
dev-front: install-front-deps
	npm --prefix front run dev

# Ensure frontend dependencies for iterative development.
install-front-deps:
	#!/usr/bin/env bash
	set -euo pipefail
	marker="front/node_modules/.package-lock.json"
	if [[ ! -f "$marker" || front/package.json -nt "$marker" || front/package-lock.json -nt "$marker" ]]; then
	  npm --prefix front install
	fi

# Install locked frontend dependencies for verification/builds.
front-ci-deps:
	npm --prefix front ci

# Build backend and frontend release artifacts.
build: build-backend build-front

# Build a tagged local image using optional settings from docker-build.local.conf.
docker $tag:
	@node scripts/docker-build.mjs "$tag"

# Build the backend release binary.
build-backend:
	cargo build -p cyder-api --release

# Build frontend assets from locked dependencies.
build-front: front-ci-deps
	npm --prefix front run build

# Run backend and frontend tests.
test: test-backend test-front

# Run backend tests.
test-backend:
	cargo test --locked --workspace

# Run frontend tests.
test-front:
	npm --prefix front test

# Run the local aggregate verification suite.
check: fmt-check log-lint test-backend front-ci-deps i18n-check test-front
	npm --prefix front run build

# Format Rust sources.
fmt:
	cargo fmt

# Check Rust formatting without writing changes.
fmt-check:
	cargo fmt --check

# Run backend log lint.
log-lint:
	cargo run -p cyder-api --bin log_lint

# Check frontend i18n coverage.
i18n-check:
	npm --prefix front run i18n:check

# Run the quick transform quality gate.
transform-gate:
	cargo run -p cyder-transform --bin transform_quality_gate -- --quick

# Run the quick transform quality gate and write a JSON report.
transform-gate-report report="/tmp/transform-quality-report.json":
	cargo run -p cyder-transform --bin transform_quality_gate -- --quick --report-out "{{report}}"
