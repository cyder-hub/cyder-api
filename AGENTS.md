# AGENTS Guidelines

This repository is a single-admin LLM gateway. It is not a multi-tenant SaaS control plane.

The unique, enabled `admin` User, fixed-role `manager` Users, and ordinary
`user` Users have browser accounts. Admin and manager can enter management;
a closed permission matrix authorizes each HTTP method and matched route.
Managers manage Providers/upstream credentials, physical/Logical Models,
Request Patch rules, pricing, Groups and memberships, and read operational
records, saved Artifact bodies, statistics and cost. They can run formal
diagnostics with the admin-selected consumer Key and read that setting.
Only admin governs accounts/roles/other Users' TOTP, wallets/plans/shared
admission limits/Keys, the global Key-count policy, and diagnostic selection.
Managers cannot read general User details or other Users' Key options; Group
membership uses its separate six-field User selector. See
[the fixed permission and identity contract](docs/user-foundation.md).

Every enabled identity has the same session-bound personal console, own Key
create/rotate/revoke, password and TOTP maintenance/recovery. Ordinary Users
cannot enter management. Personal statistics, credit, historical records,
model connection guides and sensitive-content policies always bind to the
current User. Role conversion preserves User/Key/Group/wallet/history/TOTP
ownership while invalidating that User's browser sessions, challenges and
approval tickets. There are no editable permissions, tenants or teams.

Use that assumption when making product and engineering decisions:

- optimize for one administrator operating the whole system
- downstream users call the proxy with issued API keys
- prioritize gateway stability, observability, and governance
- do not introduce RBAC, teams, workspaces, or end-user portals unless explicitly requested

## Current Product Status

The codebase already has:

- four public downstream protocol families: OpenAI, Responses, Anthropic, and Gemini
- four upstream wire families: OpenAI, Responses, Anthropic, and Gemini
- Ollama deployments are connected through the ordinary `OPENAI_COMPATIBLE` Source recipe; they do not add a fifth wire family or branded runtime path
- deep protocol transformation, including streaming/tool/reasoning/multimodal paths
- provider/model/User management, with API Keys issued beneath Users
- single-target Logical Models with renameable public names, four-protocol base-name directory/execution, group-based logical/physical authorization, and immutable version-bound historical model identity
- User governance with shared RPM/concurrency, a shared wallet and replenishment plan; Key expiry and credential state remain Key-scoped
- admin/manager-managed User Groups with DENY-precedence Provider/physical/Logical Model rules and one optional default group for newly created Users; admin governs the database-backed global Key-count policy (default 5)
- six personal console pages: Home, Records, Statistics, Models, Keys and Sensitive content under `/app/account`, plus Profile; all three identities share their own User-bound views
- whole-request personal statistics directly from retained facts, exact posted wallet transactions, call-name-specific cURL/Python/TypeScript connection examples, and closed safe failure categories/actions
- a 32-step paired SQLite/PostgreSQL migration chain: frozen steps 27/28/29/30 retain their historical 85/766, 73/667, 55/489 and 43/389 boundaries; step 31 transactionally converts no-tool Source30 facts to native V24, reaching 43 business tables/401 columns (maximum 30); step 32 preserves all native V24 data while extending the Provider TEXT checks for OpenCode Go and Command Code
- native immutable Evidence V24 writes/reads in request_record/request_record_data/request_record_tool/request_artifact (30/28/26/14 columns), zero/one/many actual tools, saved independent owner P/W/U and participation/usage/pricing flags, independent transform status and safe events, atomic User-wallet debit and no-JSON statistics; V22/V23 decoding is confined to frozen verification and step-31 conversion
- Pricing V5 JSON Rate Cards with fixed units of one million Tokens and one Image/Request, USD/CNY, schema-1 calendars, immutable model-owned adjustments, one shared rational USD/CNY fact history and User-owned wallet/plan governance
- provider runtime aggregation and dashboard operational signals
- optional current-process Prometheus/OpenMetrics export at fixed root `/metrics`, with dedicated optional Bearer auth, bounded scrape concurrency, hard Provider/Source series budgets, and no database history replay
- fixed 10-task single-instance supervision with a bind-time startup barrier, critical Evidence shutdown/exit behavior, owner-preserving Writer drain/Join, and read-only Manager, Prometheus, and Dashboard projections
- bounded two-stage process shutdown with stop-accept, a linearized dispatch fence, request/stream grace and force cancellation, ordered persistence/worker/database drain, and an absolute global deadline
- append-only selected management result records, with one independent best-effort write after the actual business result and no audit admission/release barrier; see [operation audit](docs/operation-audit.md)
- native split management resource/today/lifetime/current/previous/models/analysis/options reads, 11 management time presets and second-precision custom ranges, independent Request/Component views with all three money measures, exact model ranking and integer quality histograms; all statistics use ordinary columns with 512-row parent/tool batches, shared two-slot/128-read admission and a startup-only 300-second budget
- default-enabled bounded persistent performance JSONL, admin-only settings/export and explicit business-data refresh without automatic polling
- retired operations notifications: no settings/events/delivery/API/UI/queue owners; an internal standalone TLS SMTP transport has local tests and no current business consumer; see [retirement boundary](docs/operations-notifications.md)
- reference Grafana/Prometheus assets under `deploy/observability`, without external deployment
- request patch rules with explain/conflict/runtime trace
- request-level log persistence with status, timing, and token summaries

R7.1 deliberately removed the legacy Cost Catalog, pricing/rating/ledger
runtime, monetary API-key budgets, request cost snapshots, Manager contracts,
and frontend cost surfaces. R7.2—R7.6 then rebuilt UsageFact, Rate Card,
CostFact, Cost Analysis, and Credit Account contracts from explicit new domain
models. These active domains do not read, adapt, or expose legacy cost facts.

Model routes, request attempts, retry/fallback, request replay/bundles,
legacy alert/notification delivery, and the generic System Config control plane were
deliberately removed before 1.0. Do not restore their old DTOs, tables,
configuration layers, or disabled skeletons. The phase-three retirement also removes the separately designed operations notification domain; do not restore it or its seven tables/Secrets/queues. Shared statistics, Evidence post-commit notifications and the other ten supervised owners remain. Future designs must begin from
explicit domain contracts and respect the ownership rules in
[`docs/backend-architecture.md`](docs/backend-architecture.md).

R9.2 single-instance task supervision and R9.3 two-stage graceful shutdown are
complete. R9.4—R9.11 Portable Config, deployment, security, capacity, Schema
freeze/rebase, and release work remain separate and are not implied by the
lifecycle runtime. Manager auth hardening remains a later priority and must not
recreate the retired request bundle contract.

When deciding what to build next, bias toward those areas.

Current upgrade and matched program/UI/config/Secret/DB/Artifact recovery are documented in
[`docs/database-refactor-phase3-upgrade.md`](docs/database-refactor-phase3-upgrade.md). Step 30 preserves Source 29 wallets, enabled plans, sessions, request/financial JSON and bodies; it resets only the diagnostic consumer selection and removes the approved old audit/diagnostic/notification state. New diagnostics keep plans/results in memory and require admin Key reselection. Step 31 preserves Source30 wallets, plans, sessions, diagnostic selection, ledger and Artifact bodies, requires an empty Source30 tool table, and rejects incompatible saved USD atomically. It converts old JSON to native V24 without rerating or adding a debit; do not delete tool history to bypass the precondition. Step 32 only extends Provider channel/Config V2 constraints; native V24 tool history is preserved and does not repeat the Source30 empty-tool precondition. Normal readers/writers accept V24 only. The historical [phase-two guide](docs/database-refactor-phase2-upgrade.md) retains step 29 semantics.
Step 29 revokes all old browser sessions, zeros User wallets and disables retained
plans while preserving Source 28 model modes/card bindings, calendars and adjustments.
Only upgrades crossing historical step 28 apply its `VALUATION_ONLY`/no-card reset;
new models default to `COST_ONLY` with no card and missing prices stay Unknown.
No effective USD/CNY fact blocks model dispatch in all four accounting modes;
initialize it through the FX management flow. Current wallet caches use User-owned
`credit_balance:v3`; a posted zero is known independently of settlement completeness.
PostgreSQL exact catalog recovery requires the verified physical backup/WAL path;
logical dumps are not an equivalent restore for this boundary. Historical step 28
behavior remains in [the phase-one guide](docs/database-refactor-phase1-upgrade.md).
Provider allowance queries use six code-owned strategies: DeepSeek, OpenRouter account
balance plus separate Key budget using the same saved credential and actual endpoint permissions,
Cline wallet/Pass, New API native quota, OpenCode Go windows and Command
Code native credits/windows. Money, points and subscription windows retain their
units and ownership; unknown owners are never blindly summed. SiliconFlow's retired
balance endpoint is not queried; no editable allowance configuration. See [allowance and detail contracts](docs/provider-balance-and-usage.md) and
[OpenCode Go / Command Code](docs/opencode-go-command-code.md). Current channel
selection uses Rules V7; Rules V6 and old 16-channel bincode fixtures remain frozen.

## Tech Stack

### Frontend

- Vue 3
- TypeScript
- Vite
- Pinia
- Vue Router
- Tailwind CSS 4
- `reka-ui`
- `class-variance-authority` for variants

### Backend

- Rust 1.89+
- Axum
- Tokio
- Serde
- Diesel
- SQLite / PostgreSQL

## Project Structure

- The Rust workspace spans `/server` plus shared crates under `/crates`.
- Frontend code lives under `/front`.

### Frontend

- `front/src/pages`: page-level management console views
- `front/src/components`: shared components, including `ui` primitives
- `front/src/services`: auth and HTTP request helpers
- `front/src/store`: Pinia stores and shared frontend types
- `front/src/router`: frontend routes and auth guards
- `front/src/layouts`: management UI layouts

### Backend

- `crates/domain`: the `cyder-domain` crate with pure business contracts, invariants, and shared IDs
- `crates/database`: the `cyder-database` crate with DB models, persistence logic, Diesel schema, migrations, and focused migration tests
- `crates/transform`: the `cyder-transform` crate with protocol decode/encode, unified IR, streaming projection, diagnostics, and transform quality tooling
- `crates/object-store`: the `cyder-object-store` crate with byte-transparent Local/S3 transport contracts and implementations
- `crates/database/migrations`: SQL migrations for SQLite and PostgreSQL
- `server/src/controller`: management API handlers
- `server/src/proxy`: gateway runtime path, auth, routing, execution, and logging
- `server/src/service`: application services, composition, cache, runtime state, evidence, Artifact policy/adapters, and request patch logic
- `server/src/utils`: shared support utilities

## Routing And Product Guidance

Treat the product as a gateway first, not a generic admin app.

Good investments:

- direct provider/model execution stability
- observability and runtime operations
- API key governance and User Group model access
- User ownership, shared admission limits, wallet and replenishment governance
- usage visibility, rate-card governance, cost analysis, and credit operations
- manager authentication hardening
- transform diagnostics with explicit evidence contracts

Retry/fallback, routing candidates, replay, and proactive alerts may return only
after their domain contracts are redesigned. Do not rebuild them by restoring
the deleted tables, DTOs, configuration, or UI.

Poor default investments:

- additional admin identities or arbitrary permission editing
- tenant models
- team/project/workspace hierarchies
- end-user billing or administration portals

## Backend Logging Guide

Use `cyder_tools::log` for backend logging:

```rust
use cyder_tools::log::{debug, info, warn, error};
```

### Log Levels

- `debug`: development-only detail or targeted production debugging
- `info`: normal operational milestones
- `warn`: degraded behavior that does not stop the system
- `error`: fatal or near-fatal failures that need attention

Prefer logs that help answer:

- which provider/model was selected
- why a request failed
- whether governance rejected the request
- whether runtime state or request logging degraded

## Frontend Guide

The frontend is a Vue admin console, not a Solid app.

### UI Conventions

- Reuse `front/src/components/ui` primitives before creating ad hoc controls.
- Follow the existing light admin visual system already used in `Dashboard.vue`, `ProviderRuntime.vue`, `ApiKey.vue`, and `Record.vue`.
- Keep management layouts practical and operations-focused for admin and fixed managers; personal pages remain User-scoped.
- Prefer Tailwind utility classes and existing helper utilities such as `cn`.
- Use `class-variance-authority` when a component genuinely has reusable variants.

### State And Data

- Use Pinia stores for shared management state.
- Use `front/src/services/http.ts` for API access instead of ad hoc fetch wrappers.
- Keep route-aware UI in `front/src/pages` and reusable logic in components/composables.

### UX Priorities

- Optimize for troubleshooting speed, not marketing polish.
- Prefer surfacing runtime state, usage, and failure context over decorative UI.
- When adding new screens, think "operator console" first.

## Configuration Notes

The app has exactly three configuration layers, in ascending priority:

- strongly typed program defaults
- one base `config.yaml` under the resolved data directory, or the file selected by `CYDER_CONFIG_PATH`
- exactly five allowlisted field overrides: `CYDER_HOST`, `CYDER_PORT`, `CYDER_LOG_LEVEL`, `CYDER_TIMEZONE`, and `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`

`CYDER_DATA_DIR` and `CYDER_CONFIG_PATH` control paths;
`CYDER_LOG_THIRD_PARTY_DEBUG` controls process logging. They are not config
field overrides. Do not add database, Redis, proxy, S3, or Secret environment
variables.

The one `cyder-api` product binary owns all supported commands:

```text
cyder-api
cyder-api serve
cyder-api check config [--format human|json]
cyder-api config example
cyder-api --help
```

`check config` returns 0 for valid config, including warnings; 1 for config
that cannot start; and 2 for usage or checker-internal failure. It is
strictly read-only and must not initialize logging or Tokio services, write
files, open listeners, connect to PostgreSQL/Redis/S3/Providers/proxies, or
claim external reachability or credential validity.

`config.example.yaml` is generated from `ConfigSpec`, is copied into release
images at `/opt/cyder/config.example.yaml`, and is never a runtime source. The
retired `config.default.yaml` and root `config.local.yaml`/`config.yaml` are
silently ignored: do not restore probing, migration, warnings, deletion, or
compatibility branches for them. Retired override files also never load, but
serve startup retains its operator warning when they remain in the data config
directory.

Debug data paths derive from `.cyder/dev`; release paths derive from
`/data/cyder` unless `CYDER_DATA_DIR` is set. The normal selected file is
`<data-dir>/config/config.yaml`; `CYDER_CONFIG_PATH` changes only that YAML
path. Keep data/config directories mode 0700 and Secret-bearing YAML mode 0600
under the service account. `jwt_secret` and
`secret_encryption.encryption_key` are required explicit YAML inputs. A JWT
change is a hard Manager-session cutover; encryption rotation uses the new
current key plus the old `previous_encryption_key` until one successful
startup, then removes the previous key.

Configuration is startup-only. Change the selected YAML or an allowlisted
field override and restart. Unknown YAML fields remain warnings; recognized
invalid values and retired fields fail validation.

Routes are fixed at `/app`, `/api`, and `/ai`. Any YAML `base_path` value or
present `CYDER_BASE_PATH` variable fails validation with a retirement error.

When `prometheus.enabled=true`, the machine endpoint is always `GET /metrics`
on the main listener and is outside `/app`, `/api`, and `/ai`. A configured
`prometheus.secret` requires its dedicated Bearer credential; without a secret,
the endpoint is anonymous and startup emits a warning. The default bind address
is `0.0.0.0`, so operators must use a secret and/or network isolation before
exposing the listener beyond a trusted network. These metrics describe only the
current process and never replay persistent metrics history. See
[`docs/prometheus-metrics.md`](docs/prometheus-metrics.md).

Web and Manager routes are under:

- `/app` and `/app/*` for the browser UI
- `/api/auth/*`, `/api/me`, and `/api/me/*` for User login and the session-bound personal console
- `/api/admin/*` for admin or manager according to the fixed per-operation permission matrix
- `/api/health` and `/api/ready` for public probes

Proxy routes are under:

- `/ai/openai/*`
- `/ai/anthropic/*`
- `/ai/gemini/*`
- aggregate `/ai/*` operations, including `/ai/chat/completions`,
  `/ai/responses`, `/ai/messages`, and `/ai/models`

Unversioned routes are recommended. `/v1` routes are direct current aliases;
Gemini model routes also expose `/v1beta`. Responses is available at
`/ai/openai/responses` and `/ai/responses`; the former `/ai/responses/*`
subtree is closed. Aggregate model directories select OpenAI, Anthropic, or
Gemini from supported headers and query credentials, while explicit roots fix
the protocol. There is no public Ollama route and
no native Ollama `/api/*` gateway contract. To connect an Ollama deployment, create
an ordinary `OPENAI_COMPATIBLE` Source whose base URL points at its OpenAI
compatibility root (normally `.../v1`), then explicitly configure the model
and enabled operations. See [Ollama through OpenAI-Compatible](docs/ollama-openai-compatible.md)
and the generated [Protocol Compatibility Matrix](docs/protocol-compatibility.md)
for the exact current routes, profiles, generation cells, utilities, evidence,
and follow-up owners.

## Command Entry Points

AI agent / vibe coding work must use native Cargo, npm, and Docker commands directly. Do not use `just` or `rtk just ...` unless the user explicitly allows `just` for the current task.

For Codex/AI agent execution, keep `rtk` as the outer command runner and do not write it into project files. Default to commands such as `rtk cargo ...`, `rtk npm --prefix front ...`, and `rtk docker ...`.

| Command | Purpose |
| --- | --- |
| `cargo run -p cyder-api` | Run backend dev server |
| `cargo build -p cyder-api --release` | Build backend release binary |
| `cargo fmt --all -- --check` | Check Rust workspace formatting |
| `cargo run -p cyder-api --bin log_lint` | Run backend log lint |
| `cargo test --locked --workspace` | Run all backend workspace tests |
| `cargo test --locked -p cyder-domain` | Run domain tests |
| `cargo test --locked -p cyder-database` | Run database tests |
| `cargo test --locked -p cyder-transform` | Run transform tests |
| `cargo test --locked -p cyder-object-store` | Run object-store tests |
| `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick` | Run transform quality gate |
| `cargo bench --locked -p cyder-transform --bench transform_benchmark` | Run the development-only transform benchmark |
| `npm --prefix front install` | Install frontend dependencies for development |
| `npm --prefix front ci` | Install locked frontend dependencies for CI/release builds |
| `npm --prefix front run dev` | Start frontend dev server |
| `npm --prefix front run i18n:check` | Check frontend i18n coverage |
| `npm --prefix front test` | Run frontend tests |
| `npm --prefix front run build` | Build frontend assets |

## Testing And Verification

- Million-scale dataset tests and verification are no longer required (user instruction, 2026-10-04). Explicitly mark similar future validation as skipped/not required and do not run it. Preserve existing results as historical evidence; continue focused correctness, integration and bounded-resource checks.
- Add tests for new backend functionality.
- Prefer integration coverage for routing/governance/logging behavior changes.
- If you touch transform logic, add or update transform tests.
- If you touch pricing or governance, add assertions at the domain level, not just controller level.

Current backend tests are broadly healthy.

## Best Practices

- Be conservative with existing behavior, especially proxy and logging paths.
- Prefer best-practice end-state design over preserving already-known weak abstractions.
- User owns current admission limits and the wallet; API Keys are subordinate credentials with lifecycle, while User Groups own current model access. Historical Key ACL rows remain evidence only.
- Outside explicit historical database boundaries, use User ownership for business-layer governance and never expose the retired global Key wallet, request/token quotas or Manager API Key DTOs.
- Use clear error handling and preserve operator-facing diagnostic value.
- When in doubt, improve debuggability.
