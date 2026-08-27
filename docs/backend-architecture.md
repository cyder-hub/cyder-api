# Backend Architecture

This document is the living ownership map for the Rust backend. Cyder is a
single-administrator LLM gateway: downstream callers use issued API keys, while
one operator manages providers, models, governance, evidence, cost controls,
and runtime health. The backend is not a tenant, workspace, or end-user portal.

## Dependency direction

Dependencies point inward toward stable contracts:

```text
controller → service → database → domain → schema/enum_def
     │          │
     │          └→ domain
     ├→ database DTO/error/read-model boundaries
     └→ provider-check proxy + transform primitives
proxy → service + domain + transform
transform → domain + schema/enum_def
config + ingress + logging + utils support the owning layers above
main composes database runtime, AppState, routers, and graceful shutdown
```

- `domain` owns business types, validation, state transitions, and immutable
  evidence contracts. It must not depend on database, service, controller,
  proxy, or transform code.
- `database` maps domain contracts to SQLite/PostgreSQL and owns transaction,
  query, migration, and database-runtime behavior. It must not contain service
  orchestration or depend on controller, proxy, or transform code.
- `service` coordinates domain and persistence work and owns application
  services, runtime state, background workers, evidence, and artifacts. It must
  not depend on controller or proxy code.
- `transform` owns protocol decode, unified IR, encode, streaming projection,
  loss audit, and quality gates. It is independent of controller, database,
  service, and proxy orchestration.
- `controller` adapts Manager/System HTTP contracts. Manager business workflows
  belong in `service/admin`; controllers may map persistence errors/read models.
  The Provider Source Check endpoint also reuses proxy transport and transform
  primitives because it validates the real upstream wire contract without
  creating a RequestRecord.
- `proxy` adapts the four public downstream protocols to direct execution and
  may use domain, service, transform, ingress, and persistence-facing evidence
  APIs. Lower layers must not depend back on it.
- `main.rs` is the process composition root. New construction and shutdown
  ordering belong in `service/bootstrap` and `service/lifecycle`, not in leaf
  handlers.

These are source-layer rules inside one Rust crate, not separate Cargo-crate
boundaries. `schema/enum_def` is the current shared wire/database enum boundary;
generated Diesel table modules remain under `schema`.

## Owner map

| Path | Owner and responsibility |
| --- | --- |
| `server/src/config` | Startup-only configuration loading, defaults, environment allowlist, and validation |
| `server/src/domain` | API key, auth, provider/model, request patch, Usage, cost/rating, FX, credit, and Request Evidence contracts |
| `server/src/database` | SQLite/PostgreSQL repositories, atomic evidence persistence, runtime admission, and startup DB access |
| `server/src/service/admin` | Manager use cases; controllers should call these services instead of assembling repository workflows |
| `server/src/service/bootstrap` | `AppState` construction and dependency wiring |
| `server/src/service/lifecycle` | Periodic-worker registry and ordered graceful shutdown |
| `server/src/service/runtime` | Provider-key selection, API-key governance, credit admission/settlement runtime, and memory/Redis adapters |
| `server/src/service/request_evidence` | Per-request evidence handle/finalizer and the sole bounded persistence writer |
| `server/src/service/artifact` | Local/S3 object capture, read, reconciliation, and lifecycle |
| `server/src/service/catalog`, `fx_rate`, `rating_context`, `reported_cost`, `cost_analysis`, `credit_replenishment` | Active R7 Rate Card, FX, rating, reported-cost, analysis, and credit application workflows |
| `server/src/transform` | Four-protocol request/response/stream transforms, controlled-loss audit, and transform quality evidence |
| `server/src/proxy/router` | Public protocol surface and route/method registration |
| `server/src/proxy/pipeline` | Authenticated admission and request execution coordination |
| `server/src/proxy/runtime/route_resolver` | One frozen direct-execution plan; no retry/fallback candidate graph |
| `server/src/proxy/runtime/materializer` | Upstream request materialization by operation and wire family |
| `server/src/proxy/runtime/executor` | Exactly-once upstream dispatch for the frozen plan |
| `server/src/proxy/runtime/transport` | Finite and streaming response transport, limits, cancellation, and terminal visibility |
| `server/src/proxy/runtime/log_writer` | Terminal RequestRecord/evidence projection into the evidence service |
| `server/src/controller` | Manager/System HTTP DTOs, extraction, authorization, response mapping, and the real-wire Provider Source Check adapter |
| `server/src/schema` | Diesel-generated SQLite/PostgreSQL tables plus shared persisted enums |
| `server/migrations` | Historical SQLite/PostgreSQL transitions; migration history is not the current application owner map |

## Runtime entry points

1. `server/src/main.rs` initializes logging, performs startup database and
   secret preparation, connects `DatabaseRuntime`, builds `AppState`, mounts
   routers under the configured base path, and drains persistence on shutdown.
2. `service::app_state::create_app_state` delegates construction to
   `service::bootstrap::AppStateBuilder`; `AppState` is the shared dependency
   container for HTTP handlers and supervised workers.
3. `controller::create_manager_router` and `controller::create_system_router`
   own management/system HTTP entry points. `proxy::create_proxy_router` owns
   `/openai`, `/responses`, `/anthropic`, and `/gemini` below the base path.
4. The proxy resolves one Source and operation plan, materializes one upstream
   request, dispatches at most once, then selects finite or SSE transport.
5. Authenticated registered operations accumulate terminal facts through the
   request evidence handle. The finalizer resolves Artifact captures and submits
   at most one `EvidenceEnvelopeV11` to the bounded writer.
6. `service/lifecycle` owns periodic workers and the ordered drain of workers,
   analysis rebuilds, request cleanup, Artifact work, evidence finalization,
   evidence persistence, and the database runtime.

The canonical public route and protocol evidence is
`docs/protocol-compatibility.yaml`; `docs/protocol-compatibility.md` is generated
from it by the `compatibility_matrix` binary.

## Current evidence and cost boundary

`EvidenceEnvelopeV11` is the current immutable write contract. Its canonical
digest covers the RequestRecord; optional UsageFact, billing/rating context,
CostFact, credit settlement/transaction/projection, and reported-cost evidence;
the ordered Diagnostic Event V3 set; and up to four initial Artifact V4
manifests. Receipt schema v11 and all relational facts commit atomically.

R7.1 permanently removed the legacy Cost Catalog, pricing/ledger, request-cost,
and monetary-budget contracts. R7.2—R7.6 created new UsageFact, Rate Card,
CostFact, Cost Analysis, and Credit Account domains. Do not bridge old rows or
DTOs into these contracts.

## Approved structural exceptions

- `server/src/schema/postgres.rs` and `server/src/schema/sqlite.rs` are generated
  Diesel schema assets; review their generator/input changes instead of applying
  ordinary hand-written file-size rules.
- `server/src/database/migration_smoke_tests.rs` is the frozen historical
  migration corpus. New behavior tests belong with the owning repository or in
  focused integration tests; do not expand this file by default.
- `db_object!` expands dual-backend model modules. Its generated module
  visibility is an accepted macro boundary; do not add warning suppressions or
  broaden hand-written APIs to hide generated `unreachable_pub` noise.
- Historical migrations and pure data/fixture assets are append-only evidence,
  not templates for current business abstractions.
- `docs/protocol-compatibility.md` is generated output. Edit the canonical YAML
  or generator and regenerate it; never hand-edit the Markdown.

An exception is not permission to add new oversized modules, lint suppressions,
or compatibility shims. New exceptions require explicit review.

## Retired capabilities

Do not restore old model-route candidates, request attempts, retry/fallback,
request replay or bundles, alert/notification delivery, or the generic System
Config control plane from deleted DTOs, tables, settings, migrations, or UI.
Any future version needs a new explicit domain contract.

There is no native Ollama wire family or `/api/*` public route. Ollama uses an
ordinary `OPENAI_COMPATIBLE` Source. There is also no RBAC, tenant, team,
workspace, end-user portal, legacy Cost Catalog, or legacy monetary-budget
compatibility surface.

## Verification entry points

Run repository checks through the documented native Cargo commands:

```bash
cargo fmt --check
cargo check --locked -p cyder-api --all-targets
cargo test --locked -p cyder-api
cargo run --locked -p cyder-api --bin log_lint
cargo run --locked -p cyder-api --bin persistence_boundary_lint
cargo run --locked -p cyder-api --bin transform_quality_gate -- --quick
cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
```
