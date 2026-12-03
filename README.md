# Cyder API

Cyder is a single-admin LLM gateway built with Rust and Vue. It connects downstream API Key callers to upstream Providers, translates protocols, applies User governance, and retains request and financial evidence.

The unique enabled admin owns accounts, roles, wallets, replenishment plans, shared admission limits and Keys. Fixed managers operate Providers, Models, Request Patch, pricing and Groups, and read operational records. Admin and managers run formal model diagnostics under their own management identities. Every enabled identity has its own Home, Records, Statistics, Models, Keys, Sensitive content and Profile under `/app/account`. Ordinary Users cannot enter management. See the [permission and identity contract](docs/user-foundation.md).

## Gateway capabilities

- Four downstream and upstream wire families: OpenAI, Responses, Anthropic and Gemini, including streaming, tools, reasoning and supported multimodal paths.
- Nineteen code-owned Sources, saved encrypted upstream credentials, explicit model capabilities and static API selection policies.
- Direct `provider/model` calls and single-target Logical Models with stable public names and Group authorization. A request freezes one target and dispatches once.
- User-owned RPM/concurrency and wallet admission. Keys are subordinate credentials with their own lifecycle and expiry. Group DENY takes precedence; Logical and physical access remain separate decisions.
- Exact pricing in USD/CNY, fixed million-Token and single-Image/Request units, shared calendars, model adjustments and rational USD/CNY facts. Requests freeze their pricing context before dispatch.
- Immutable primary/tool usage and saved pricing, wallet and USD amounts, with at most one atomic request debit. Unknown amounts remain distinct from known zero.
- Local or S3 request Artifacts, safe transform diagnostics, personal sensitive-content protection, formal model diagnostics with cost evidence and zero User-wallet debit, operation result records and bounded performance logs.
- Dashboard/runtime views, fact-only management and personal statistics, `/api/health`, `/api/ready`, and optional current-process Prometheus/OpenMetrics at `/metrics`.

Ollama Cloud has its own Source for conversation, anonymous model discovery and manual balance queries. Self-hosted Ollama continues to use `OPENAI_COMPATIBLE` at its compatibility root, normally ending in `/v1`. See the [Ollama Cloud guide](docs/ollama-cloud.md), [self-hosted Ollama configuration](docs/ollama-openai-compatible.md) and generated [protocol matrix](docs/protocol-compatibility.md).

Cyder has one gateway instance and one administrator. Editable permissions, tenants, teams, workspaces, request retry/fallback, replay, proactive notifications and Portable Config are outside the product contract.

## New installation

Install into a fresh database and independent empty Artifact, Redis and performance-log locations. SQLite and PostgreSQL share 43 business tables and 386 columns. The base `20261106000000` is followed by diagnostic accounting migration `20261203000000`. Startup seeds the three current settings and supplies the global `PRESET` FX fact of 72691/10907 CNY per USD when the FX table is empty. Initialize the first admin through the browser.

For later releases, keep the same database. Startup applies pending Diesel migrations in order. Normal business downloads and exports remain available. See the [deployment guide](docs/deployment.md) for installation, storage ownership, manual inputs and backup responsibility.

After browser bootstrap, configure Providers and credentials, Models and Groups, then initialize the effective USD/CNY fact. Every dispatch requires that fact, including modes without a wallet debit. Create Users and issue their Keys; set pricing and wallet policy deliberately. New model scenes default to `COST_ONLY` without a card, and missing prices remain Unknown.

## Configuration and development

Use Rust 1.89+, Node.js 24+ and npm for local development and verification. Docker is used for isolated PostgreSQL, Redis and MinIO verification.

Use `just dev` for the native development loop. For local container tests, pass an
explicit tag to `just docker`. A short tag names an image in the `cyder-api`
repository. A full image reference keeps its repository and explicit tag.

```sh
just docker 1.0.0-beta.56
just docker myrepo/cyder-api:test
```

Local builds read optional `KEY=value` settings from `docker-build.local.conf` in the
repository root. Git ignores this file. Omit unused entries, and enable at most one
of the two Cargo sources.

```ini
HTTP_PROXY=http://proxy.example:1081
HTTPS_PROXY=http://proxy.example:1081
NO_PROXY=localhost,127.0.0.1,crates.example

# CARGO_SPARSE_INDEX=https://crates.example/api/v1/cratesio/
# CARGO_VENDOR_DIR=.tmp/docker-cargo-vendor
```

With just proxy settings or no configuration file, the recipe runs the standard
Docker build. For a mirror, supply its credential-free HTTP(S) sparse index URL
including the trailing slash. For a vendor directory, prepare the locked sources
with `cargo vendor --locked --offline --respect-source-config .tmp/docker-cargo-vendor`
and refresh them when the lockfile changes. Omit `--offline` once if the host
needs to download missing crates.

For either local Cargo source, Buildx starts `Dockerfile.local` from the
production `rust-tools` stage and supplies the resulting tools to the main
Dockerfile. The main Dockerfile owns compilation, frontend assets, packaging
and the entrypoint. For final delivery verification use the same direct build
as CI, for example `docker build --pull -t cyder-api:delivery .`. The runtime
and builder base both use the patch tag `alpine:3.24.4`. To upgrade Alpine,
update that tag in `Dockerfile` and `base.Dockerfile`. Packages installed by
`apk` receive the versions available in the Alpine 3.24 repositories at build time.

### Release symbols

The linux/amd64 runtime image ships a stripped executable. Master Image exports
the symbols from the same Rust link to a separate GHCR package named
`<repository>-symbols`. Before tagging a commit, the workflow reads the
executable's ELF Build ID, checks the archive's Build ID, and resolves a known
function address offline. Reused commit images use the existing
`buildid-<ELF Build ID>` tag. A release records the platform, Build ID and
digest-pinned symbols image in `release-manifest.json` under `symbols`.
Keep that package accessible to operators for the lifetime of the corresponding
deployments and rollbacks. Its read permissions can be managed independently.

For a local deployment, use the same checkout and local Cargo source settings
for both targets. These commands build and verify local images.

```sh
node scripts/docker-build.mjs local
node scripts/docker-build.mjs local --symbols
node scripts/image-symbols.mjs --local cyder-api:local cyder-api-symbols:local
```

For offline diagnosis, take the symbols digest reference from the deployed
release manifest. Use the ELF-relative instruction address from the core or
the process's load map for PIE executables.

```sh
ref=$(jq -r .symbols.digestRef release-manifest.json)
container=$(docker create --platform linux/amd64 "$ref" /unused)
docker cp "$container:/cyder-api.symbols.gz" ./cyder-api.symbols.gz
docker rm "$container"
gzip -dc cyder-api.symbols.gz > cyder-api.symbols
readelf -n cyder-api.symbols
addr2line -f -C -e cyder-api.symbols "$ELF_ADDRESS"
```

The current release profile preserves function names for this lookup. Source
line numbers require line information at compile time.

Configuration has exactly three layers: strongly typed defaults, one selected YAML, and five field overrides: `CYDER_HOST`, `CYDER_PORT`, `CYDER_LOG_LEVEL`, `CYDER_TIMEZONE`, `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`.

A standalone binary reads `config.yaml` beside the executable. `CYDER_CONFIG_PATH` selects a different file. Docker sets it to `/data/cyder/config.yaml`. A missing selected file stops startup. Local paths in YAML resolve against the selected file's directory, including when Cargo, a service manager or Docker starts the program from another working directory. PostgreSQL and Redis URLs and S3 locators retain their protocol semantics.

For a new development instance, create a private copy of the minimal example in the repository root.

```bash
export CYDER_CONFIG_PATH="$PWD/config.yaml"
(umask 077; set -o noclobber; cat config.example.yaml > "$CYDER_CONFIG_PATH")
```

Generate the two keys with the commands in the example and replace the placeholders in `config.yaml`. For joint frontend/backend development, run `just dev` from the repository root. Open `http://localhost:8000/app/` with the default port, or use your configured browser origin.

Vite listens on the effective YAML `host` and `port` (including the usual environment overrides). Rust binds a private, OS-assigned port on `127.0.0.1`. The launcher passes the bound port to Vite through the frontend-only `CYDER_DEV_BACKEND_PORT` environment variable. Vite forwards `/api` and `/ai` there. A busy public port fails startup; Ctrl-C shuts down both processes. For an HTTPS development domain, forward HTTP and WebSocket traffic to the configured Vite port and set `manager_auth.browser_origin` to the exact external origin.

For a standalone Rust server, use:

```bash
cargo run --locked -p cyder-api --bin cyder-api -- check config
cargo run --locked -p cyder-api --bin cyder-api -- serve
```

Every YAML must set `db_url` to a SQLite path or PostgreSQL URL. The minimal example selects `./data/db/cyder.sqlite`. Local Artifacts default to `./data/artifacts`, and performance logs use `./data/logs/performance`. These paths and absolute alternatives can be set through `db_url`, `request_artifact.backend.root` and `performance_log.directory`. Choose an independent directory for each new installation. The [complete configuration reference](config.example.full.yaml) lists all startup fields, including optional Redis and S3 variants. Unknown YAML fields warn and invalid values fail. `CYDER_LOG_THIRD_PARTY_DEBUG` controls process logging.

For frontend-only work against an already running server, `just dev-front` uses Vite’s standalone port (normally 5173). Its proxy defaults to `127.0.0.1:8000`; set `CYDER_DEV_BACKEND_PORT` for a different backend. The browser origin must match the URL used for login.

The fixed product command tree is:

```text
cyder-api
cyder-api serve
cyder-api check config [--format human|json]
cyder-api config example [--full]
cyder-api --help
```

`check config` is read-only and offline. Exit 0 means valid local composition, including warnings; 1 means configuration cannot start; 2 means usage or checker failure. It does not prepare directories, connect to dependencies, open listeners or validate remote credentials. The generated [config example](config.example.yaml) is documentation, not a runtime source.

Changing JWT configuration invalidates browser sessions. For encryption rotation, configure the new current key and the old `previous_encryption_key`, complete one successful startup, then remove the previous key. See [security](docs/security-hardening.md).

### Publish the builder base image

Once the workflow is on the default branch, run **Actions → Builder Base
Image → Run workflow** and select the desired ref, or run
`gh workflow run base-image.yml --ref master`.
The workflow builds `base.Dockerfile` for `linux/amd64` and publishes the
same `build-<run ID>-<attempt>` tag to GHCR and Docker Hub. It uses the
repository variable `DOCKERHUB_NAMESPACE`, the secrets `DOCKERHUB_USERNAME`
and `DOCKERHUB_TOKEN`, and the job's package-write `GITHUB_TOKEN` for GHCR.

The builder copies Rust 1.99.1 and Node.js 26.13.1 with npm from their
official `alpine3.24` images into the patch-pinned Alpine base.

Once both registry digests match, the run summary provides the exact
`FROM ... AS base` line for the product Dockerfile. Adopt it in a separate
change. The builder ships jemalloc, and the Rust stage enables it during compilation.

## HTTP surfaces

| Surface | Path |
| --- | --- |
| Browser UI | `/app` and `/app/*` |
| Browser authentication | `/api/auth/*` |
| Session-bound personal console | `/api/me` and `/api/me/*` |
| Fixed admin/manager operations | `/api/admin/*` |
| Public process probes | `/api/health`, `/api/ready` |
| Explicit protocol roots | `/ai/openai/*`, `/ai/anthropic/*`, `/ai/gemini/*` |
| Aggregate operations | `/ai/chat/completions`, `/ai/responses`, `/ai/messages`, `/ai/models` and the registered utilities |
| Key-authenticated owning-User balance | `GET /ai/account/balance` |
| Optional machine metrics | `GET /metrics` |

Unversioned proxy routes are recommended; `/v1` aliases and Gemini `/v1beta` aliases use the same current contracts. Responses is available at `/ai/openai/responses` and `/ai/responses`. Aggregate directories choose the protocol from supported credentials/headers; explicit roots fix it. [Connection examples](docs/connection-examples.md) show exact call-name-specific cURL, Python and TypeScript usage. [Wallet balance](docs/provider-balance.md) reads the current Key owner's posted balance without generation admission or billing facts.

## Code and verification

The workspace contains `crates/domain` for pure contracts, `crates/database` for SQLite/PostgreSQL persistence, `crates/transform` for protocol projection, `crates/object-store` for byte-transparent Local/S3 transport, `server` for application composition and HTTP, and `front` for the Vue console. See the [architecture](docs/backend-architecture.md) and [frontend guide](front/README.md).

```bash
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick
cargo run --locked -p cyder-api --bin log_lint
cargo run --locked -p cyder-api --bin persistence_boundary_lint
cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
npm --prefix front run i18n:check
npm --prefix front test
npm --prefix front run build
npm --prefix front run security:check
node front/tests/browser/console.mjs
```

Dedicated PostgreSQL, Redis and S3 cases must be explicitly discovered and run with isolated resources; an ignored or empty selection is not a pass. See [test ownership and commands](docs/backend-architecture.md#verification). Million-scale datasets are `SKIPPED_NOT_REQUIRED`.

The sole benchmark entry is `node scripts/benchmark/run.mjs`. Its [tracked contract](benchmarks/contract.md) defines 315 scenarios across transform, pricing/evidence, reads/statistics, wallet/admission, gateway/Artifact and frontend. Check runs write under `.tmp/benchmark-check/`; formal runs write under `.tmp/benchmark-runs/`. The repository retains the [core report](benchmarks/baseline/report.md) and [scenario summaries](benchmarks/baseline/report.json), including source identity, environment and observed failures. Raw samples, journals and intermediate files are local run outputs; the retained report explicitly states when those files are no longer available. Collection completion does not imply every operation succeeded; Busy, timeout and failure observations remain separate. There is no historical comparison or performance threshold.

## Operator references

- [Deployment](docs/deployment.md), [security and client identity](docs/web-security-client-identity.md), [security acceptance](docs/security-hardening.md).
- [User ownership and permissions](docs/user-foundation.md), [personal console](docs/user-console.md), [model management](docs/model-management.md).
- [Pricing and calendars](docs/periodic-pricing.md), [saved money and FX](docs/request-cost-usd.md), [statistics](docs/home-usage-accounting.md).
- [Provider allowance](docs/provider-balance-and-usage.md), [formal diagnostics](docs/model-diagnostics.md), [sensitive content](docs/sensitive-content.md).
- [Artifacts](docs/request-payload-artifacts.md), [operation records](docs/operation-audit.md), [observability](docs/observability.md), [Prometheus](docs/prometheus-metrics.md), [performance logs](docs/performance-logs.md).
- [OpenAPI contracts](docs/openapi/) and [external monitoring examples](deploy/observability/README.md).
