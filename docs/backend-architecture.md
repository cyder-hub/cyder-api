# Backend Architecture

This document is the living ownership map for the Rust backend. Cyder is a
single-administrator LLM gateway: downstream callers use issued API keys, while
one operator manages providers, models, governance, evidence, cost controls,
and runtime health. The backend is not a tenant, workspace, or end-user portal.
The cross-owner security and local acceptance summary is maintained in
[Security hardening and acceptance](security-hardening.md).

## Dependency direction

Cargo and source dependencies point inward toward stable contracts:

```text
cyder-api
├──→ cyder-domain
├──→ cyder-database ─────→ cyder-domain
├──→ cyder-transform ────→ cyder-domain
└──→ cyder-object-store

Inside cyder-api:
controller → service → cyder-database + cyder-domain + cyder-object-store
proxy      → service + cyder-database + cyder-domain + cyder-transform
config + ingress + logging + utils support the owning application layers
main composes DatabaseRuntime, AppState, routers, the owned HTTP runtime, and bounded shutdown
```

- `cyder-domain` owns business types, validation, state transitions, shared ID
  generation, and immutable evidence contracts. It has no default features and
  must not depend on Diesel, database schema, Tokio, application configuration,
  service, controller, proxy, or transform code.
- `cyder-domain::portable_config::container` owns the database-independent
  Container V1 envelope limits, module ordering, and deterministic metadata
  encoding shared by the Resource V2 contract. Container V1 remains because
  Resource V2 packages use it; Resource V1 has no production reader.
- `cyder-database` maps domain contracts to SQLite/PostgreSQL and owns Diesel
  adapters/schema, transactions, repositories, migrations, database runtime,
  and startup DB access. Its optional `test-support` feature is never enabled
  by production dependencies. It must not contain service orchestration or
  depend on application configuration, controller, proxy, or transform code.
- `cyder-transform` owns protocol decode, unified IR, encode, streaming
  projection, loss audit, reported-cost wire observation, and quality tooling.
  It may depend on `cyder-domain`, but is independent of application config,
  controller, database, service, and proxy orchestration.
- `cyder-object-store` owns byte-transparent Local/S3 transport, generic keys,
  conditional writes, multipart operations, scans, startup probes, and
  redacted transport errors. It does not own Artifact encoding, business keys,
  persistence, reconciliation policy, workers, or logging, and it has no
  dependency on the other workspace crates.
- `service` coordinates domain and persistence work and owns application
  services, runtime state, background workers, evidence, and Artifact policy,
  codec, adapters, and lifecycle. It must not depend on controller or proxy
  code.
- `controller` adapts Manager/System HTTP contracts. Manager business workflows
  belong in `service/admin`; controllers may map persistence errors/read models.
  The Provider Source Check endpoint also reuses proxy transport and transform
  primitives because it validates the real upstream wire contract without
  creating a RequestRecord.
- `proxy` adapts the four public downstream protocols to direct execution and
  may use domain, service, transform, ingress, and persistence-facing evidence
  APIs. Lower layers must not depend back on it.
- `main.rs` is the process composition root. Its synchronous CLI dispatch runs
  help, `config example`, and `check config` before logging, Tokio, or global
  runtime configuration initialization. New service construction and shutdown
  ordering belong in `service/bootstrap` and `service/lifecycle`, not in leaf
  handlers.

Business enums live only in `cyder-domain`; private local adapters in
`cyder-database` implement Diesel mappings without adding Diesel derives to the
domain types. Application-owned configuration loading, secret encryption and
startup rotation orchestration remain in `cyder-api`; the database crate
receives narrow configuration, secret-transform and ID-generation contracts.

## Owner map

| Path | Owner and responsibility |
| --- | --- |
| `crates/domain/src` | `cyder-domain`: API key, auth, provider/model, single-target Logical Model and its pure public-name Registry/impact contracts, request patch, Usage, cost/rating, FX, credit, Request Evidence, and shared ID contracts |
| `crates/domain/src/portable_config/container.rs`, `crates/domain/src/portable_config/v2` | Shared Container V1 envelope plus the only supported Resource V2 writer/reader contracts, validation, import plans, references/counts and golden fixtures; no database/schema/Manager dependency |
| `crates/database/src` | `cyder-database`: SQLite/PostgreSQL repositories, Portable Config snapshot/eligibility/apply adapters, connection-scoped public-name state loading/final-state validation, private Diesel enum adapters/schema, atomic evidence persistence, immutable USD CostFact/backfill storage, runtime admission, and startup DB access |
| `crates/database/src/cost_usd` | Immutable `cost_usd_fact` and `request_record_usd_initial` persistence, historical USD backfill run state, keyset-bounded batches, FX/CostFact identity checks, and dual-backend transaction boundaries |
| `crates/database/migrations` | One R9.9 terminal development baseline plus ordered, paired R9.7 Resource V2-only and 2026-09-15 USD CostFact/projection and Provider-root balance-query increments for each of SQLite and PostgreSQL; startup accepts only the exact known prefix and rejects unknown/partial histories before writes |
| `crates/database/tests` | Terminal schema, repository, capacity and dedicated PostgreSQL integration contracts; PostgreSQL cases require the explicit test database |
| `crates/transform/src` | `cyder-transform`: four-protocol request/response/stream transforms, unified IR, diagnostics, reported-cost wire observation, and transform quality contracts |
| `crates/transform/src/bin`, `crates/transform/benches` | Transform quality gate and development-only benchmark; neither depends back on `cyder-api` |
| `crates/object-store/src` | `cyder-object-store`: generic byte-transparent Local/S3 transport facade, safe Local implementation, S3 conditional/multipart/scan/probe behavior, and redacted errors |
| `server/src/config` | One `ConfigSpec`, typed defaults, deterministic YAML/environment merge and provenance, pure validation, redacted reports, reference rendering, path resolution, and serve-only path preparation; it never persists a default config snapshot |
| `server/src/cli.rs`, `server/src/main.rs` | Fixed single-binary command grammar and synchronous offline dispatch before logging/Tokio/global config; `main.rs` alone continues into serve composition |
| `server/src/logging.rs`, `server/src/logging/contract.rs` | Line-oriented structured event formatting, request observation scope, monotonic typed identities, strict Proxy event schemas, level dispatch, and the exactly-once request completion latch; not a persistence or production subscription layer |
| `server/src/service/admin` | Manager use cases, including Logical Model CRUD/rename/report, quick publish, target switch, public-name/lifecycle Preview/Apply, and Provider/Model/Source/Patch/ACL mutation orchestration; controllers should call these services instead of assembling repository workflows |
| `server/src/service/admin/portable_config` | Resource V2-only Portable Config codec/crypto, Export/Inspect/Preview/Apply/Status orchestration, safe projections, target ID/Secret remapping and restart-required response semantics; it does not own generic CRUD or runtime hot reload |
| `server/src/service/portable_config_runtime.rs` | Process-local restart-required latch and activation projection owned by `AppState`; it is cleared by a fresh process and never persisted as configuration |
| `server/src/service/bootstrap` | `AppState` construction and dependency wiring |
| `server/src/service/provider_balance`, `server/src/service/account_balance` | Shared bounded current-Provider balance orchestration and independent downstream API Key account snapshot read; neither owns generation routing, historical evidence, balance-result persistence, or a background worker |
| `server/src/service/lifecycle` | Fixed 12-task single-instance Supervisor, bind-time startup barrier, critical-fault signal, process shutdown phase/cause/deadline owner, Proxy request registry and dispatch fence, periodic-worker registry, and ordered owner-preserving shutdown |
| `server/src/service/http_server.rs` | Project-owned Hyper/Hyper-util accept and connection runtime; stops accept at draining, requests per-connection graceful close, and aborts/reaps remaining connections at force cancellation |
| `server/src/service/metrics` | Two explicit metrics domains: `MetricsService` owns persistent historical rollups/read models, while `metrics/process` owns the per-AppState current-process Prometheus Registry, typed recorders, bounded entity collectors, runtime snapshot projection, and exporter |
| `server/src/service/runtime` | Provider-key selection, API-key governance, credit admission/settlement runtime, and memory/Redis adapters |
| `server/src/service/request_evidence` | Per-request evidence handle/finalizer and the sole bounded persistence writer |
| `server/src/service/artifact` | Request Artifact codec, business-key-to-`ObjectKey` adapter, capture/read workers, evidence, reconciliation policy, error projection, and lifecycle |
| `server/src/service/catalog` | One trusted Provider/Model/Logical public-name runtime catalog, Memory/Redis cache adapters, `r53:` schema publication/retirement, and fail-closed whole-Catalog plus API Key ACL mutation fences |
| `server/src/service/fx_rate`, `rating_context`, `reported_cost`, `cost_analysis`, `cost_analysis/usd_backfill`, `credit_replenishment` | Active R7 Rate Card, FX, rating, reported-cost, Cost Analysis/projection, bounded historical USD backfill, and credit application workflows; USD backfill remains owned by Cost Analysis and is not a new Supervisor task |
| `server/src/proxy/router` | Public protocol surface and route/method registration |
| `server/src/proxy/pipeline` | Authenticated admission and request execution coordination |
| `server/src/proxy/runtime/route_resolver` | Strict direct (`provider/model`) or exact Logical Registry (no `/`, base or derived suffix) resolution into one frozen public/base identity, physical target, Selected Source, and Patch trace; no miss fallback or retry/fallback candidate graph |
| `server/src/proxy/runtime/materializer` | Upstream request materialization by operation and wire family, including the first exact unsupported-observability-Header filter |
| `server/src/proxy/runtime/executor` | Exactly-once upstream dispatch for the frozen plan |
| `server/src/proxy/runtime/transport` | Finite and streaming response transport, limits, cancellation, terminal visibility, and the final Header sanitizer immediately before real dispatch |
| `server/src/proxy/runtime/log_writer` | Terminal RequestRecord/evidence projection into the evidence service |
| `server/src/controller` | Manager/System HTTP DTOs, extraction, authorization, response mapping, minimal liveness/readiness, the fixed root Prometheus machine endpoint, the base-path account-balance route, and the real-wire Provider Source Check adapter |
| `server/src/controller/portable_config` | Strict Manager Portable Config routes, multipart/body limits, secret-governance reauthentication boundary, no-store/download headers, stable error mapping, and safe Inspect/Preview/Apply/Status DTO adaptation |

The terminal relational baseline contains 54 business tables on both SQLite
and PostgreSQL. Every table has at most 32 columns, and Diesel uses only its
default `32-column-tables` support. Root/Version/Credential ownership, typed
immutable Evidence, and narrow rebuildable projections replace the retired
wide tables; startup accepts an empty target or the exact current baseline and
rejects old, unknown, or partial schemas before writing.

## Runtime entry points

1. `server/src/main.rs` first parses the fixed command grammar. Help,
   `config example`, and read-only/no-network `check config` return without
   logging, Tokio services, global config, path preparation, or external
   clients. No arguments and explicit `serve` then initialize logging, validate
   config, prepare local paths, perform database and Secret preparation,
   connect `DatabaseRuntime`, build `AppState`, pass the supervised-task startup
   barrier, bind and mount routers, and concurrently drive the owned HTTP
   runtime plus lifecycle shutdown. Unix SIGTERM/SIGINT streams are installed
   before the startup event; after the bounded owner drain, the remaining
   global budget is passed to Tokio `Runtime::shutdown_timeout`.
2. `service::app_state::create_app_state` delegates construction to
   `service::bootstrap::AppStateBuilder`; the builder creates `AppLifecycle`
   before component-owned Writer tasks spawn and registers every fixed task.
   `AppState` is the shared dependency container for HTTP handlers and
   supervised workers. Production explicitly starts, seals, and awaits the
   catalog before listener bind; tests opt in to worker startup.
3. `controller::create_manager_router` and `controller::create_system_router`
   own management/system HTTP entry points. `controller::account_balance` owns
   the independent base-path `GET /account/balance` route, outside every public
   protocol family. `proxy::create_proxy_router` owns
   `/openai`, `/responses`, `/anthropic`, and `/gemini` below the base path.
   When explicitly enabled, `controller::prometheus` mounts `GET /metrics` at
   the listener root, independently of `base_path`, Manager authentication, and
   Proxy middleware. `controller::system` mounts base-path-relative `/health`
   and `/ready`; liveness is dependency-free, while readiness consumes only the
   Database Runtime probe and Evidence Writer lifecycle.
4. The proxy resolves either a direct name or one enabled Logical Model to one
   physical Model and one Source, freezes that request identity and operation
   plan, materializes one upstream request, dispatches at most once, then
   selects finite or SSE transport. Direct resolution and directory projection
   require the physical Model's `is_direct_access_enabled`; Logical resolution
   deliberately ignores that flag. Logical ACL is independent of direct
   Provider/Model ACL; Usage, Cost, credit, and upstream Artifact ownership
   remain physical.
5. Authenticated registered operations accumulate terminal facts through the
   request evidence handle. The finalizer resolves Artifact captures and submits
   at most one `EvidenceEnvelopeV14` to the bounded writer. V14 carries the
   optional initial USD valuation while preserving the closed V11–V13 canonical
   encoders.
6. `service/lifecycle` owns task registration, execution-state supervision,
   critical-fault notification, periodic workers, and the ordered drain of
   workers, analysis rebuilds, request cleanup, Artifact work, evidence
   finalization, evidence persistence, and the database runtime. Evidence and
   Artifact components retain their queue, lifecycle, handle, deadline, abort,
   drain, and Join ownership.

Every public proxy request also owns one `RequestObservationContext`. The outer
protocol middleware creates its canonical Request ID; authentication, frozen
plan resolution, and Provider credential selection attach stable IDs
monotonically. Streaming and cleanup tasks re-enter the same context. The
context emits at most one `proxy.request_completed` after the real terminal
outcome; HTTP response formation is only `proxy.http_response_ready`. Early
failures without Request Evidence use the same completion latch. The exact
schema, safety, level, Manager-event, and verification contracts are in
[`docs/observability.md`](observability.md).

## Single-instance task supervision boundary

`AppLifecycle` owns one in-process `TaskSupervisor` with the following fixed
catalog and order. It is not a scheduler, persisted history, dependency-health
model, or multi-instance coordination protocol.

| Order | Task ID | Policy |
| --- | --- | --- |
| 1 | `request_evidence_persistence` | `CRITICAL` |
| 2 | `request_evidence_post_commit` | `DEGRADABLE` |
| 3 | `request_artifact_writer` | `DEGRADABLE` |
| 4 | `request_artifact_reconciler` | `DEGRADABLE` |
| 5 | `catalog_memory_cache_cleanup` | `DEGRADABLE` |
| 6 | `api_key_governance_reconciliation` | `DEGRADABLE` |
| 7 | `metrics_reconciliation` | `DEGRADABLE` |
| 8 | `cost_analysis_reconciliation` | `DEGRADABLE` |
| 9 | `fx_rate_refresh` | `DEGRADABLE` |
| 10 | `credit_replenishment` | `DEGRADABLE` |
| 11 | `credit_runtime_reconciliation` | `DEGRADABLE` |
| 12 | `manager_session_cleanup` | `DEGRADABLE` |

The Supervisor owns registration, the closed execution state/failure category,
monotonic timestamps and counters, terminal detection, and the critical-fault
signal. Registry-owned periodic workers run through its wrapper. Evidence and
Artifact tasks instead receive reporters and terminal guards, while the owning
components keep their authoritative business lifecycle and Join handles. A
normal stop passes through `STOPPING` and becomes `STOPPED` only after the
owner joins the task; an already terminal `FAILED` or `DEGRADED` task is not
rewritten as healthy shutdown.

Startup registration is sealed and cannot change at runtime. Before listener
bind, the barrier waits for every enabled task to enter its run body and leave
`STARTING`; it does not wait for a first business tick. An early critical
Evidence persistence failure prevents bind. An early degradable failure stays
visible as `DEGRADED` without blocking service. During service, the first
external signal or critical fault selects the shutdown cause. Evidence marks
its existing lifecycle failed before publishing a critical fault. External
shutdown exits `0`; a Supervisor critical fault exits `1` after using the same
bounded shutdown path.

The existing Manager System Overview and Dashboard endpoints project the same
current snapshot in catalog order, and the Dashboard embeds a read-only
desktop/mobile view. Prometheus reads the same in-memory snapshot. None of
these surfaces offers task actions, raw errors, restart, dynamic IDs, or task
history. `/ready` first rejects every phase after `RUNNING`, otherwise performs
the R8.3 Database Runtime plus Evidence Writer accepting checks and then
rechecks the phase; no degradable task is added to readiness. `/health` remains
dependency-free liveness while the process is alive.

## Two-stage process shutdown boundary

`AppLifecycle` is the single monotonic owner of shutdown cause, phase, and
absolute deadlines. The fixed sequence is:

```text
RUNNING -> DRAINING -> REQUEST_GRACE -> FORCE_CANCEL
        -> PERSISTENCE_DRAIN -> WORKER_DEPENDENCY_STOP -> EXIT
```

At `DRAINING`, readiness fails, the owned HTTP runtime stops accepting, and
the request registry closes registration and dispatch admission under the same
lock. A request that already won its one-shot dispatch permission may make its
single upstream call; a shutdown-first request is rejected before dispatch.
The four public protocol surfaces share typed cancellation and a response Body
guard, so request ownership extends through Body EOF, error, or drop.

Already-dispatched requests may finish during `REQUEST_GRACE`. At
`FORCE_CANCEL`, the lifecycle cancels remaining upstream, stream, and client
work and the HTTP owner aborts/reaps remaining connections. First terminal
cause wins: a pre-commit gateway shutdown projects the protocol-native 503
`gateway_shutdown_error`, while a committed stream keeps its HTTP status and
records shutdown interruption without overwriting an earlier client cancel,
timeout, upstream failure, or success. Usage, Cost, Credit, Artifact, response
visibility, upstream outcome, API-key/concurrency leases, and the unique
RequestRecord continue to be finalized by their existing owners.

Persistence shutdown is owner-driven and deadline-clamped in this order:
request cleanup, Artifact Reconciler, Artifact Writer, Evidence Finalizer,
RequestRecord Writer, Cost Analysis rebuilds, periodic workers, and Database
Runtime. Each owner stops admission, returns a bounded completion/timeout/
abort/unfinished/gap report, and retains authority over any aborted JoinHandle;
the lifecycle does not copy queue state. The startup-only `shutdown` YAML group
defaults to 60 seconds request grace, 15 seconds force-cancel grace, and a
300-second total timeout. It has no environment override. A second signal
escalates immediately to force cancellation without changing the first cause;
later signals are audited once and never bypass persistence. Deployment-level
termination grace remains R9.6's responsibility and must exceed the application
deadline.

R9.3 added no route, Manager/UI action, Prometheus series, Redis key, retry, or
fallback path. The terminal baseline retains `gateway_shutdown_error` in the
RequestRecord cancellation CHECK; archived upgrade SQL is no longer executed.

## Current-process metrics boundary

R8.2 adds a per-AppState `ProcessMetrics` Registry and optional
`PrometheusExporter`. It observes only events and synchronous Runtime Snapshots
formed by the current process. Process restart resets Counters, Histograms,
in-flight state, and entity budgets; the exporter never reads or replays
database rollups. The existing `MetricsService`, its reconciliation worker, and
Manager historical metrics remain the sole owners of persistent historical
aggregation.

Persistent Metrics uses one idempotency marker plus Request, Usage, and HTTP
rollup tables. Every bucket is exactly 60 seconds; `metrics.rollup_bucket_seconds`
accepts only `60`. Repair deletes markers and all three rollup kinds for a
complete minute, then reloads RequestRecord and UsageFact in bounded batches
before reingesting that minute. It does not create a configurable bucket family
or replay database history into Prometheus.

The outer protocol surface records request start and in-flight state. The
existing `RequestObservationContext` completion CAS records one terminal
request observation and releases in-flight state, including failure and
cancellation paths. `EvidenceFinalizer` projects immutable Usage, Cost,
governance, and Transform facts before asynchronous writer admission. Custom
collectors synchronously whitelist Evidence Writer, Artifact Writer, Database
Runtime, and the fixed Task Supervisor snapshot fields; a scrape does not run
a readiness probe, backend health check, or database history query. The four
Supervisor families have a hard ceiling of 84 additional series.

`GET /metrics` is disabled by default. When enabled it shares the main listener
at the fixed root path and optionally requires a dedicated Bearer secret from
startup configuration. Anonymous mode is an operator-selected exposure and
emits one startup warning; network/TLS isolation remains deployment-owned. A
single blocking encode permit, fixed two-second timeout, bounded error bodies,
and panic isolation keep exporter failures outside Proxy and Evidence results.
The complete endpoint, reset, labels, cardinality, and metric catalog is in
[`docs/prometheus-metrics.md`](prometheus-metrics.md).

This metrics boundary deliberately does not define liveness, readiness,
dependency criticality, or a unified health value. R8.3 owns those decisions
through the narrow System controller contract below; current-process samples
remain raw observations and are not replayed from stored facts. R8.4 owns the
historical Transform diagnostics direct-read and navigation work described
below.

## System liveness and readiness boundary

`server/src/controller/system.rs` owns two anonymous, base-path-relative
machine endpoints with fixed minimal bodies:

- `GET /health` does not receive `AppState`, probe a dependency, or perform
  async work. It always returns `200 {"status":"ok"}` while the process can
  serve the handler.
- `GET /ready` returns `200 {"status":"ok"}` only when
  `DatabaseRuntime::readiness_probe()` succeeds immediately and the current
  `EvidenceWriterSnapshot.lifecycle` is `OPEN`. It otherwise returns
  `503 {"status":"error"}`.

The readiness handler reads the existing authorities through the narrow
`AppState::database()` and `AppState::evidence_writer()` accessors; it does not
copy state or infer readiness from queue depth, historical gaps, cumulative
errors, or a configurable threshold. Redis and its Memory/Database runtime
fallbacks, Artifact Writer, Metrics reconciliation, Prometheus, Provider
checks, and Manager queries are degradable and do not participate. Component
detail stays in structured events and raw current-process Metrics rather than
the anonymous JSON response.

The exact unsupported Header policy is owned once by
`cyder-domain::request_patch`. Materializers filter downstream
`traceparent`/`tracestate`/`baggage`, and
`proxy/runtime/header_policy.rs` removes every value again beside the sole
`reqwest` builder in `send_materialized_request`. Request Patch validation and
runtime revalidation prevent rules from reintroducing them; canonical
`X-Request-ID`, Provider authentication, protocol-specific Headers, responses,
and Evidence remain separate contracts.

The canonical public route and protocol evidence is
`docs/protocol-compatibility.yaml`; `docs/protocol-compatibility.md` is generated
from it by the `compatibility_matrix` binary.

## Historical Transform diagnostics read boundary

The terminal schema exposes immutable RequestRecord and Diagnostic V3
Transform facts as one historical read contract. `cyder-domain` owns the closed
read outcome, segment status, explicit severity, and pure request/segment
classifier. Atomic Evidence persistence writes the typed Diagnostic payload and
its narrow `request_transform_segment_projection` and
`request_transform_issue_projection` children. The database Transform reader
owns equivalent classification, fixed-window global and per-Source aggregates,
Top Issue grouping, and the predicates reused by RequestRecord list filtering.
The single-request Transform and Timeline readers remain the sole owners of
diagnostic detail.

The read model distinguishes same-wire `NOT_REQUIRED`, observed normal
`LOSSLESS`/`PASSTHROUGH`, five persisted issue outcomes, and inferred
`EVIDENCE_INCOMPLETE`; a completely unreached request is counted separately and
does not become an outcome bucket. Global and per-Source queries support only
the fixed 15-minute, 1-hour, 6-hour, and 24-hour half-open windows. Dashboard
uses the 1-hour global summary, while Provider Runtime embeds one compact signal
per current Source for its selected fixed window. Both surfaces navigate to the
existing Record list with absolute time boundaries and closed typed filters.

RequestRecord list filtering adds no diagnostic rows to its response. Its six
Transform query keys use one request classification predicate and, when issue
fields are present, one correlated same-row `EXISTS`; cursor version 2 includes
these values in its fingerprint. The Manager surface remains the three existing
routes for Dashboard, Provider Runtime, and RequestRecord. It uses the existing
Manager authentication and `Cache-Control: no-store` boundary, and query
failure fails the owning response safely rather than fabricating empty or
healthy data.

The SQLite/PostgreSQL implementation uses bounded RequestRecord scans and the
two indexed Transform projections. Those children are written only as part of
the immutable Evidence transaction; there is no independent Transform cache,
worker, rollup, endpoint, or page. Current Provider/Model configuration cannot
reinterpret historical rows, and this read path is not used by Proxy execution,
Evidence finalization, Prometheus, or readiness.

## Current balance-query boundary

Provider external-balance configuration is nullable current state on the
Provider root. It participates in the aggregate revision CAS and Portable
Resource V2, but not `ProviderVersion`; a configuration-only change does not
append historical state. The Manager batch service snapshots eligible enabled
Providers and credentials, compiles each Provider expression once, then re-reads
each credential before use. All concurrent batches share 16 permits, while each
Key gets a five-second deadline only after acquiring a permit. URL, auth type,
display currency, proxy choice, and expression come exclusively from the
Provider root configuration—Source selection and generation request patches do
not participate.

The separate downstream `GET {base_path}/account/balance` path hashes the
presented current API Key and loads its current lifecycle plus account and
projection in one SQL snapshot. It uses the existing lifecycle dispatch fence
and Portable restart latch, but deliberately bypasses generation ACL, admission,
quota, routing, evidence, cost, settlement, and request logging. It cannot read
another account and performs no mutation.

Both paths are request-driven, non-streaming, and `no-store`. They add no
supervised task, poller, retry/fallback path, Prometheus history, database result
table, or persisted error/time record. Provider results are held only by the
management console's in-memory Pinia session store. Exact external arithmetic
uses checked Decimal strings; the account route formats persisted picos directly
and exposes a JSON number only as a non-authoritative convenience field. See
[`docs/provider-balance.md`](provider-balance.md) for the operator contract and
the two OpenAPI documents.

## Current evidence and cost boundary

`EvidenceEnvelopeV14` is the current immutable write contract. Its canonical
digest delegates the existing RequestRecord, optional frozen Logical Model
ID/name/revision snapshot, UsageFact, billing/rating context, CostFact, credit
settlement/transaction/projection, reported-cost evidence, ordered Diagnostic
Event V3 set, and up to four initial Artifact V4 manifests to V13, then adds
the optional initial USD source/valuation capture. Receipt schema v14 and all
relational facts commit atomically. The independent V11/V12/V13 canonical/hash
contracts remain closed and byte-stable for historical verification; the USD
capture is never retrofitted into those older encoders.

The USD ownership and operational rules are maintained in
[`docs/request-cost-usd.md`](request-cost-usd.md). Invariant highlights are:
the original-currency CostFact remains the source of truth, USD picos and FX
ratios stay exact, account settlement has its own readiness rules, a missing
USD valuation does not fail an otherwise admissible request, and historical
backfill appends only a matching immutable `cost_usd_fact`. Cost Analysis may
rebuild its derived USD columns, but it cannot rewrite RequestRecord, Evidence,
CostFact, credit, or USD facts.

Logical Model is a public-name and authorization aggregate, not a second
execution, pricing, or metering layer. R5.1—R5.4 support base CRUD, quick
publish, revision/fingerprint-checked rename and target switch, Logical
deletion, physical direct-access governance, four-protocol base/derived
directory and execution, and independent `LOGICAL_MODEL` API Key ACL. A pure
domain Registry derives every family from current Logical, target Model,
declared Source/binding, and Request Patch Variant projections; it adds no
persistent table, variant identity, ACL, or Evidence version. Disabled or
temporarily unavailable Sources retain ownership, while `expose_in_models`
affects only directory projection.

Lifecycle V2 and all name-family-changing writers use one canonical public-name
impact projection. Preview is stateless; Apply recomputes contract version,
SHA-256 fingerprint, and the transaction's final Registry under the Catalog
mutation fence. Conflicts, stale previews, and non-monotonic repair roll back
without side effects. Model/Provider combination deletion soft-deletes the
current configuration graph atomically but never cascades into historical
RequestRecord, UsageFact, CostFact, credit, or Artifact evidence.

All execution-affecting Provider, Model, Source, Source Config, Request Patch,
Rate Card binding, Logical, and lifecycle writers enter the same whole-Catalog
mutation fence before database work. A successful commit publishes exactly one
complete trusted snapshot; rollback/no-op republishes the authoritative prior
database state; an invalid startup Registry or publication failure remains
fail-closed for every Catalog reader until repairs remove the final diagnostic.
`r53:` is the current cache namespace, and startup retires `r52:`, `r51:`, and
`r315:` best-effort without reading any as a fallback. API Key ACL uses its
independent keyed fence.

Availability Explain is a static projection over exactly one already-published
trusted Catalog snapshot plus an optional already-published API-key snapshot.
The shared kernel is consumed by Manager Explain, the real route resolver, and
Models directory projection. It evaluates Logical state/ACL, target, operation,
Source, Request Patch plan, upstream operation, and protocol bridge, but never
selects Provider credentials, decrypts secrets, consumes governance capacity,
performs a health probe or network request, or persists an execution plan. A
mutating or stale Catalog/API-key snapshot fails closed; `r53:` deliberately
remains the cache schema prefix for this release.

At request time, an exact Registry lookup freezes the full requested Logical
name, base identity, suffix, physical target, Selected Source, and evaluated
Patch plan. Logical ACL applies once to the family; Provider/Model ACL is not
stacked onto it. A Registry miss never falls back to physical resolution, and a
request never re-evaluates live Patch state after the plan is frozen. Responses
retain the full public identity and existing Evidence V14 records both public
and physical facts.

R5.4 preserves requested Logical identity as immutable request-time evidence:
the RequestRecord owns the Logical ID/name/revision, exact requested name,
namespace, variant, and suffix alongside the physical Provider/Model/Source.
Terminal persistence splits immutable request identity from wide timing, URL,
outcome and error facts through the one-to-one `request_record_detail`; the
retired `request_record_url_snapshot` no longer exists. Cost Analysis copies
only immutable request/usage evidence into narrow rebuildable request and
measure projections. It can filter by current Logical ID, exact historical
name, or namespace and group into tagged
Logical buckets, but it does not introduce Logical pricing, rerating, runtime
health or Dashboard rollups. Schema upgrade marks the projection as requiring
a rebuild while UsageFact, CostFact, and other immutable facts remain
unchanged. Process startup does not run the rebuild; it only records an orphaned
`REBUILDING` state as interrupted so that it can be started manually again. The
management console reports a required rebuild once after entry and the
administrator starts the bounded rebuild explicitly from Settings. A clean
installation has no old projection rows and remains ready without a rebuild.
Retry/fallback and multi-target routing are not part of this boundary.

`ArtifactObjectKeyV1` remains a Request Artifact business contract in
`cyder-domain::request_evidence`. The application validates and maps it to the
generic `cyder_object_store::ObjectKey`; the transport crate neither derives nor
interprets RequestRecord or Artifact semantics.

R7.1 permanently removed the legacy Cost Catalog, pricing/ledger, request-cost,
and monetary-budget contracts. R7.2—R7.6 created new UsageFact, Rate Card,
CostFact, Cost Analysis, and Credit Account domains. Do not bridge old rows or
DTOs into these contracts.

## Approved structural exceptions

- `crates/database/src/schema/postgres.rs` and
  `crates/database/src/schema/sqlite.rs` are generated
  Diesel schema assets; review their generator/input changes instead of applying
  ordinary hand-written file-size rules.
- `crates/database/src/migration_smoke_tests.rs` verifies empty terminal
  initialization, same-version restart, and non-destructive rejection of old,
  unknown, or partial schemas. New repository behavior tests belong with the
  owning repository or in focused integration tests.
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
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo test --locked -p cyder-domain
cargo test --locked -p cyder-database
cargo test --locked -p cyder-transform
cargo test --locked -p cyder-object-store
cargo run --locked -p cyder-api --bin log_lint
cargo run --locked -p cyder-api --bin persistence_boundary_lint
cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick
cargo bench --locked -p cyder-transform --bench transform_benchmark
cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
```

For the structured-log boundary specifically, use
`direct_execution_regression::observability`, the related Streaming/Logical
filters, and `log_lint` listed in the
[Observability Contract](observability.md). The per-request observer used by
those log-capture tests is test-only; production current-process metrics use the
typed R8.2 recorders described in the
[Prometheus Metrics Contract](prometheus-metrics.md). Cyder 1.0 intentionally
has no production log subscription, W3C Trace/Span support, OTLP exporter, or
reliable event-delivery interface.
