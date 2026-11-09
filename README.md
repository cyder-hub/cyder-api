# Cyder API

Cyder is a single-admin LLM gateway built with Rust and Vue. It connects downstream API Key callers to upstream Providers, translates protocols, applies User governance, and retains request and financial evidence.

The unique enabled admin owns accounts, roles, wallets, replenishment plans, shared admission limits, Keys and diagnostic identity selection. Fixed managers operate Providers, Models, Request Patch, pricing, Groups and diagnostics, and read operational records. Every enabled identity has its own Home, Records, Statistics, Models, Keys, Sensitive content and Profile under `/app/account`. Ordinary Users cannot enter management. See the [permission and identity contract](docs/user-foundation.md).

## Gateway capabilities

- Four downstream and upstream wire families: OpenAI, Responses, Anthropic and Gemini, including streaming, tools, reasoning and supported multimodal paths.
- Eighteen code-owned Sources, saved encrypted upstream credentials, explicit model capabilities and static API selection policies.
- Direct `provider/model` calls and single-target Logical Models with stable public names and Group authorization. A request freezes one target and dispatches once.
- User-owned RPM/concurrency and wallet admission. Keys are subordinate credentials with their own lifecycle and expiry. Group DENY takes precedence; Logical and physical access remain separate decisions.
- Exact pricing in USD/CNY, fixed million-Token and single-Image/Request units, shared calendars, model adjustments and rational USD/CNY facts. Requests freeze their pricing context before dispatch.
- Immutable primary/tool usage and saved pricing, wallet and USD amounts, with at most one atomic request debit. Unknown amounts remain distinct from known zero.
- Local or S3 request Artifacts, safe transform diagnostics, personal sensitive-content protection, formal billed model diagnostics, operation result records and bounded performance logs.
- Dashboard/runtime views, fact-only management and personal statistics, `/api/health`, `/api/ready`, and optional current-process Prometheus/OpenMetrics at `/metrics`.

Ollama connects through an ordinary `OPENAI_COMPATIBLE` Source at its compatibility API root, normally ending in `/v1`. See [Ollama configuration](docs/ollama-openai-compatible.md). The generated [protocol matrix](docs/protocol-compatibility.md) defines supported routes, operations and projection limits.

Cyder has one gateway instance and one administrator. Editable permissions, tenants, teams, workspaces, request retry/fallback, replay, proactive notifications and Portable Config are outside the product contract.

## New installation

Install into a fresh database and independent empty Artifact, Redis and performance-log locations. Both SQLite and PostgreSQL use the same 43-business-table, 386-column base and one technical registration, `20261106000000`. Startup creates only four settings; the first admin is initialized through the browser.

Existing schema chains are rejected. Cyder does not upgrade, import, convert, export or delete an existing installation. Keep existing databases, objects, configuration, Secrets and logs independent. Normal business downloads and exports remain available. The [deployment guide](docs/deployment.md) defines installation, storage ownership, manual inputs and backup responsibility.

After browser bootstrap, configure Providers and credentials, Models and Groups, then initialize the effective USD/CNY fact. Every dispatch requires that fact, including modes without a wallet debit. Create Users and issue their Keys; set pricing and wallet policy deliberately. New model scenes default to `COST_ONLY` without a card, and missing prices remain Unknown.

## Configuration and development

Use Rust 1.89+, Node.js 24+ and npm for local development and verification. Docker is used for isolated PostgreSQL, Redis and MinIO verification.

Configuration has exactly three layers: strongly typed defaults, one selected YAML, and five field overrides: `CYDER_HOST`, `CYDER_PORT`, `CYDER_LOG_LEVEL`, `CYDER_TIMEZONE`, `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`.

`CYDER_DATA_DIR` selects the data root. `CYDER_CONFIG_PATH` selects only the YAML path. `CYDER_LOG_THIRD_PARTY_DEBUG` controls process logging. Database, Redis, proxy, S3, JWT and encryption configuration belongs in YAML. Configuration is startup-only; unknown YAML fields warn and recognized invalid values fail validation.

Debug paths derive from `.cyder/dev`; release paths derive from `/data/cyder`. The selected default file is `<data-dir>/config/config.yaml`. Choose an unused private directory for a new local installation:

```bash
export CYDER_DATA_DIR="$PWD/.cyder/new-install"
install -d -m 0700 "$CYDER_DATA_DIR/config"
(set -o noclobber; cargo run --locked -p cyder-api --bin cyder-api -- config example > "$CYDER_DATA_DIR/config/config.yaml")
chmod 0600 "$CYDER_DATA_DIR/config/config.yaml"
```

Edit the generated YAML before startup. Replace all placeholders, including the required explicit `jwt_secret` and `secret_encryption.encryption_key`. The example describes release paths: remove its explicit `db_url` to derive SQLite from the selected data root, or set the intended fresh database URL. Keep data/config directories mode 0700 and Secret-bearing YAML mode 0600 under the service account.

```bash
cargo run --locked -p cyder-api --bin cyder-api -- check config
cargo run --locked -p cyder-api --bin cyder-api -- check config --format json
cargo run --locked -p cyder-api --bin cyder-api -- serve
```

Run the frontend in another terminal:

```bash
npm --prefix front ci
npm --prefix front run dev
```

The fixed product command tree is:

```text
cyder-api
cyder-api serve
cyder-api check config [--format human|json]
cyder-api config example
cyder-api --help
```

`check config` is read-only and offline. Exit 0 means valid local composition, including warnings; 1 means configuration cannot start; 2 means usage or checker failure. It does not prepare directories, connect to dependencies, open listeners or validate remote credentials. The generated [config example](config.example.yaml) is documentation, not a runtime source.

Changing JWT configuration invalidates browser sessions. For encryption rotation, configure the new current key and the old `previous_encryption_key`, complete one successful startup, then remove the previous key. See [security](docs/security-hardening.md).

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

The sole benchmark entry is `node scripts/benchmark-baseline.mjs`. Its [tracked contract](scripts/benchmark/contract.md) defines 315 scenarios across transform, pricing/evidence, reads/statistics, wallet/admission, gateway/Artifact and frontend. Check runs write under `target/`; formal runs write under `benchmarks/baseline/`. The [formal index](benchmarks/baseline/manifest.json) links raw samples, environment and outcomes. Collection completion does not imply every operation succeeded; Busy, timeout and failure observations remain separate. There is no historical comparison or performance threshold.

## Operator references

- [Deployment](docs/deployment.md), [security and client identity](docs/web-security-client-identity.md), [security acceptance](docs/security-hardening.md).
- [User ownership and permissions](docs/user-foundation.md), [personal console](docs/user-console.md), [model management](docs/model-management.md).
- [Pricing and calendars](docs/periodic-pricing.md), [saved money and FX](docs/request-cost-usd.md), [statistics](docs/home-usage-accounting.md).
- [Provider allowance](docs/provider-balance-and-usage.md), [formal diagnostics](docs/model-diagnostics.md), [sensitive content](docs/sensitive-content.md).
- [Artifacts](docs/request-payload-artifacts.md), [operation records](docs/operation-audit.md), [observability](docs/observability.md), [Prometheus](docs/prometheus-metrics.md), [performance logs](docs/performance-logs.md).
- [OpenAPI contracts](docs/openapi/) and [external monitoring examples](deploy/observability/README.md).
