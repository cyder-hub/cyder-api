# AGENTS Guidelines

## Product and identity contract

This repository is a single-admin LLM gateway. Optimize for stable direct execution, governance, observability and operator troubleshooting.

The unique enabled `admin`, fixed-role `manager` Users and ordinary `user` Users have browser accounts. Admin and manager enter management under a closed matrix of exact HTTP methods and matched routes. Managers manage Providers/credentials, physical and Logical Models, Request Patch, prices/calendars, Groups and memberships, and read operational records, saved Artifacts, statistics and cost. Admin and managers run formal diagnostics under their own verified management identities.

Only admin governs accounts/roles/other Users' TOTP, wallets/plans/shared admission limits/Keys and global Key-count policy. Managers cannot read general User details or another User's Key options. Group membership uses its separate six-field User selector. See [identity and permissions](docs/user-foundation.md).

Every enabled identity has its own Home, Records, Statistics, Models, Keys, Sensitive content and Profile under `/app/account`, own Key create/rotate/revoke, and password/TOTP maintenance and recovery. Personal data always binds to the session User. Ordinary Users cannot enter management. Role conversion preserves all business ownership and TOTP, while invalidating that User's sessions, challenges and approval tickets.

Do not add editable permissions, RBAC, tenants, teams, projects, workspaces or another administrative identity. API Keys are subordinate credentials; User owns admission limits and the wallet, and Groups own current model access. Do not restore Key wallets, monetary Key budgets, request/token quotas, retry/fallback, request attempts, replay/bundles, notifications, SMTP, generic System Config or Portable Config.

## Current contracts

- Four downstream/upstream wire families: OpenAI, Responses, Anthropic and Gemini. Nineteen code-owned Sources reuse them. `OLLAMA_CLOUD` registers Chat Completions, Responses and Messages with default root `https://ollama.com/v1`. Self-hosted Ollama uses ordinary `OPENAI_COMPATIBLE` at its compatibility root. The four wire families and existing public routes cover both.
- A direct `provider/model` or exact Logical public name resolves to one physical target. Logical public names, derived suffixes, Group DENY precedence, physical direct-access control and hosted-tool authorization keep separate meanings. One request freezes its plan and dispatches once.
- SQLite/PostgreSQL share a 43-table, 386-column business schema and the ordered migration history `20261106000000`, `20261203000000`. Startup owns the outer transaction and seeds `fx.automatic_enabled`, `user.default_group_id` and `user.max_keys_per_user` at one timestamp. Business DDL seeds no accounts or models. The first admin is created in the browser. Use one new version per change by default, with a paired Diesel migration for SQLite and PostgreSQL. Split versions only when the upgrade requires separate migration boundaries. Released migrations are immutable. Startup accepts an applied prefix of the embedded history and runs the pending suffix in order. Full schema snapshots belong in tests.
- Request/data/tool/Artifact have 30/29/28/14 columns. Immutable evidence saves the actual consumer User/Key/credential for ordinary requests and the management actor User with a null downstream Key pair for new formal diagnostics. It preserves public and physical version identity, zero/one/many tools, independent P/W/U and participation/usage/pricing flags. Ordinary reference columns protect saved price/calendar/adjustment/FX identities, including zero amounts.
- Pricing uses USD/CNY, picos (`10^-12`), fixed one-million-Token and one-Image/Request units, exact rational FX and immutable model-owned adjustments. `factor_permille=1000` means one, allowed range 0…1000000; reject excess input precision rather than silently rounding. New scenes default to `COST_ONLY` without a card; missing prices remain Unknown, including factor zero.
- Startup commits the global `PRESET` fact of 72691/10907 CNY per USD only when the entire FX table is empty. Every dispatch requires a committed effective USD/CNY fact frozen with `pricing_at`, after applicable wallet admission. Missing effective FX blocks dispatch in all four modes. Uncertain FX commit recovery/publication and clock rollback fail closed; do not rerate history or backfill saved USD.
- User wallet reads/writes use the database directly. The terminal transaction posts at most one actual debit equal to owner W totals, atomically with evidence. A known posted zero is independent of settlement completeness. There is no wallet cache, unknown counter, wallet notification queue or all-history balance reconciliation.
- Statistics use ordinary columns, 512-row parent/tool batches and exact integer sums/ranking. Management/personal records and statistics share two executing slots, at most 128 accepted reads including running reads, and a startup-only 300-second default budget. Backend ownership survives cancellation until real completion. No JSON statistics, query-result cache, rebuild or projection worker.
- The fixed eight supervised owners are Evidence persistence, Artifact Writer, Artifact reconciler, Catalog memory cleanup, FX refresh, credit replenishment, session cleanup and performance-log Writer. Critical Evidence faults trigger shutdown. Startup has a bind-time barrier; shutdown uses stop-accept, a linearized dispatch fence, bounded grace/force cancellation, ordered owner-preserving drain/Join and one absolute deadline.
- Operation audit attempts one independent best-effort result after the actual selected business outcome. It cannot roll back business work or gate authorized Secret/Artifact release; there is no audit admission or worker.
- Artifact uses one startup-selected Local/S3 backend, independent content/object byte SHA values, conditional small-object publication, bounded multipart and orphan protection. A new install uses an independent empty location; never adopt or clean an existing object's root/prefix.
- Formal diagnostics use verified admin/manager authority and saved upstream targets. Plans/proofs/results stay in memory, with three immediate execution permits. Each dispatch uses normal evidence and committed FX. Each actual owner participates in cost according to its original mode and effective pricing. Diagnostic wallet settlement is `NOT_REQUIRED`. Management keeps historical diagnostic consumers and real debits visible in saved evidence. Personal records and statistics include only `STANDARD`, while the wallet ledger retains real historical diagnostic debits without a linked request ID. Sensitive policies are current-User-only, with request-owned maps and safe immutable summaries.
- Provider allowance uses seven fixed code strategies: DeepSeek, OpenRouter, ClinePass, New API, OpenCode Go, Command Code and Ollama Cloud. Ollama Cloud uses the fixed official balance endpoint and keeps its two USD pools separate. Preserve money/point/window units and proven owners; unknown owners are not summed. These snapshots do not govern generation or create financial facts.

See [backend ownership](docs/backend-architecture.md), [money/FX](docs/request-cost-usd.md), [pricing](docs/periodic-pricing.md), [allowance](docs/provider-balance-and-usage.md), [diagnostics](docs/model-diagnostics.md) and the generated [protocol matrix](docs/protocol-compatibility.md).

## Workspace and implementation

The Rust workspace consists of `server` and shared crates under `crates`; frontend code is under `front`.

| Path | Ownership |
| --- | --- |
| `crates/domain` | Pure business contracts, invariants and IDs; no application/HTTP/database dependency |
| `crates/database` | Current repositories, base DDL, Diesel schema, transactions and bounded DB runtime |
| `crates/transform` | Four-wire decode/IR/encode, streams, diagnostics and quality tooling |
| `crates/object-store` | Generic byte-transparent Local/S3 transport |
| `server/src/controller` | Authentication, fixed permissions, HTTP extraction and response mapping |
| `server/src/proxy` | Admission, resolution, materialization, one dispatch, transport and finalization |
| `server/src/service` | Application composition, trusted snapshots, domain orchestration and runtime owners |
| `front/src/pages` | Routed page workflows and page-private components/composables |
| `front/src/components` | Shared components and `ui` primitives |
| `front/src/services` | Shared HTTP/auth clients and domain API DTOs |
| `front/src/store`, `router`, `layouts` | Shared Pinia state, routes/guards and console shells |

Prefer the owning public domain/repository/service contract. Keep dependencies directed inward. Do not add compatibility aliases, old-format fallbacks, duplicate calculators, historical seeds or replacement format metadata. Preserve real business version IDs/revisions, credential generations, external protocol/dependency versions, release versions and password algorithm parameters.

For Request Patch, preserve ordinary revision-checked CRUD/reenable/delete, inheritance, Explain and Registry checks. Mutation preview/apply tickets are outside the contract. Validate final Source/request-contract/body encoding: reserved Headers are gateway-owned, multipart BODY Patch fails explicitly, and supported JSON image rules use their specific contract.

Use `cyder_tools::log::{debug, info, warn, error}`. Debug is targeted detail, info operational milestones, warn degraded operation, and error fatal/near-fatal failure. Explain selection, failure, governance or evidence/runtime degradation with safe typed facts. Do not log credentials, arbitrary Provider bodies, SQL/parameters or sensitive content.

## Frontend

Use Vue 3, TypeScript, Vite, Pinia, Vue Router, Tailwind CSS 4 and reka-ui. Follow the established minimal light black/white/gray console and shared [layout/density conventions](docs/frontend-console-conventions.md). Use existing `front/src/components/ui` controls, `cn`, and reusable variants only when needed.

Page-private logic stays in page composables; Pinia is for cross-page state. Services use `front/src/services/http.ts`; API DTOs belong to services/types, not the global store. Shared visual components receive actions through props/events rather than calling management APIs.

Keep admin/manager management practical and personal pages User-scoped. Maintain account-switch cancellation/clearing, mobile behavior, local fault recovery, exact money strings and explicit unknown states. Do not poll business data or put implementation details into user decisions. See [front/README](front/README.md).

## Configuration and routes

There are exactly three configuration layers in ascending priority:

1. Strongly typed program defaults.
2. One required YAML selected by `CYDER_CONFIG_PATH`, otherwise `config.yaml` beside the executable.
3. Exactly five field overrides: `CYDER_HOST`, `CYDER_PORT`, `CYDER_LOG_LEVEL`, `CYDER_TIMEZONE`, `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`.

Local paths resolve relative to the selected YAML; `CYDER_LOG_THIRD_PARTY_DEBUG` controls process logging. Do not add database, Redis, proxy, S3 or Secret environment variables. Other environment field names and unselected configuration files do not load. Unknown YAML keys warn; recognized invalid values fail. YAML does not interpolate `${...}`. Configuration is startup-only.

Local data defaults to `./data/` beside the YAML for every build. Docker selects `/data/cyder/config.yaml`; Cargo development explicitly selects the repository-root YAML. Data/config directories are mode 0700 and Secret-bearing YAML mode 0600 under the service account. Every YAML must explicitly set `db_url` (a nonblank SQLite path or PostgreSQL URL), `jwt_secret` and `secret_encryption.encryption_key`. JWT changes invalidate browser sessions. Encryption rotation uses a new current key and old `previous_encryption_key` through one successful startup, then removes the previous key.

Generate the minimal `config.example.yaml`, full `config.example.full.yaml` and identical minimal deployment copy with `node scripts/config-examples.mjs` from `ConfigSpec`. Both root examples ship under `/opt/cyder/`. The single product binary owns:

```text
cyder-api
cyder-api serve
cyder-api check config [--format human|json]
cyder-api config example [--full]
cyder-api --help
```

The offline checker returns 0 for valid configuration including warnings, 1 for configuration that cannot start, and 2 for usage/checker failure. It never initializes logging or Tokio services, writes paths, opens listeners, connects to dependencies or claims external reachability/credential validity.

Routes are fixed:

- `/app` and `/app/*`: browser UI.
- `/api/auth/*`, `/api/me`, `/api/me/*`: User login and current personal console.
- `/api/admin/*`: exact admin/manager permission matrix.
- `/api/health`, `/api/ready`: public probes.
- `/ai/openai/*`, `/ai/anthropic/*`, `/ai/gemini/*`: explicit proxy roots.
- `/ai/*`: aggregate registered operations, including `/ai/chat/completions`, `/ai/responses`, `/ai/messages`, `/ai/models`.
- `GET /ai/account/balance`: independent current-Key-owner wallet read.
- `GET /metrics`: optional current-process endpoint on the main listener.

Recommend unversioned proxy routes. `/v1` aliases and Gemini `/v1beta` aliases are external protocol routes with the same current semantics. Responses also uses `/ai/openai/responses`; `/ai/responses` is an operation, not a subtree. Explicit directories fix the protocol; aggregate directories use supported headers/query credentials.

Prometheus has its own optional Bearer credential and bounded scrape admission. The default listener binds 0.0.0.0. Without a secret metrics are anonymous and startup warns; expose only under appropriate credential/network controls. It never replays persistent history. See [metrics](docs/prometheus-metrics.md).

## Commands and verification

AI execution uses native Cargo/npm/Docker with `rtk` as the outer runner. Do not put `rtk` into scripts or CI and do not use `just` unless the user explicitly permits it for the task. Commands below omit the outer runner for human/script use.

Persistent repository tooling uses Node.js (`.mjs`), not Python. Keep executable tools and helpers in `scripts`, benchmark contracts and final reports in `benchmarks`, isolated SDK dependency manifests in `tests/connection-examples`, and other final verification reports in `docs/reports`. Project-local temporary files, logs, raw measurements and verification environments belong under the ignored `.tmp/`; `target/` is reserved for build artifacts. Python clients generated by the product remain test subjects, with Node.js owning their setup and verification.

```bash
cargo run --locked -p cyder-api --bin cyder-api
cargo build --locked -p cyder-api --release
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo test --locked -p cyder-domain
cargo test --locked -p cyder-transform
cargo test --locked -p cyder-database --features test-support --test contracts
cargo test --locked -p cyder-object-store --features test-support --test contracts
cargo run --locked -p cyder-api --bin log_lint
cargo run --locked -p cyder-api --bin persistence_boundary_lint
cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick
cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
npm --prefix front ci
npm --prefix front run i18n:check
npm --prefix front test
npm --prefix front run build
npm --prefix front run security:check
node front/tests/browser/console.mjs
node scripts/benchmark/run.mjs --group all --check --output .tmp/benchmark-check
```

Add current-contract tests for new backend behavior. Routing/governance/evidence changes need integration coverage; transforms need transform tests; money/governance need domain assertions. Use current `TestDatabase`, current native fixtures and application builders, with one owned database/runtime and explicit drain. Do not revive stage fixtures or shared global database overrides. Different LazyLock YAML configurations need separate processes; serial test threads do not reset them.

External cases must be discovered and selected explicitly. Use dedicated loopback PostgreSQL resources, separate Redis namespaces and dedicated MinIO buckets via `CYDER_TEST_POSTGRES_URL`, `CYDER_TEST_REDIS_URL` and the existing `CYDER_S3_CONFORMANCE_*` test variables. They are test-process inputs, not product overrides. Missing selected resources fail; ignored or zero-selected tests do not pass. [Backend verification](docs/backend-architecture.md#verification) lists the exact PG/Redis/S3 and HTTP targets.

Only remove temporary resources created for the task and verified by recorded ownership. Never reset an existing development/production database, Artifact root, Redis namespace or log directory. New install does not authorize deleting old data. Do not deploy, publish or push without the user's instruction.

The unified benchmark has 315 fixed scenarios in six groups. Check and formal runs use the same legal parameters but separate output trees; check samples never fill formal counts. Use the [tracked benchmark contract](benchmarks/contract.md), real commits, independent correctness oracles, complete raw samples and truthful Busy/timeout/failure outcomes. No paid upstreams, history comparison or performance threshold. Million-scale datasets are `SKIPPED_NOT_REQUIRED`; focused correctness, integration and bounded-resource checks remain required.

Documentation describes current facts and constraints. Regenerate protocol/config outputs from their owning source and keep OpenAPI/TS fields and permissions aligned. Do not add historical upgrade guides, process narratives or archived benchmark dependencies.
