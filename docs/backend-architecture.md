# Backend Architecture

This document is the living ownership map for the Rust backend. Cyder is a
single-administrator LLM gateway: downstream callers use issued API keys, while
the unique `admin` owns account and financial governance and fixed `manager`
Users operate Providers, Models, Request Patch, pricing, Groups and diagnostics.
The backend has no editable permission, tenant or workspace model. All three
identities have seven session-bound personal pages plus Profile and own Key,
password and TOTP maintenance. Ordinary Users never reach `/api/admin`;
management routes authorize the exact method/matched path against the closed
operation matrix. See [identity and permissions](user-foundation.md). Downstream requests continue to authenticate with API Keys.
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
- Ordinary Portable Config is unavailable during R10 channel development.
  Its fixed `/api/admin/portable-config/*` paths retain administrator authentication but return the same
  503 before reading input. No Container/Resource reader, writer, apply graph,
  or process restart latch remains in the production dependency graph.
- `cyder-database` maps domain contracts to SQLite/PostgreSQL and owns Diesel
  adapters/schema, transactions, repositories, migrations, database runtime,
  and startup DB access. Its optional `test-support` feature is never enabled
  by production dependencies. It must not contain service orchestration or
  depend on application configuration, controller, proxy, or transform code.
- `cyder-transform` owns protocol decode, unified IR, encode, streaming
  projection, loss audit, diagnostics, and quality tooling.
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
  Saved-object Provider checks and the model-diagnostics plan/execute API enter
  the formal proxy execution path and create ordinary RequestRecord, UsageFact,
  CostFact, settlement, and immutable diagnostic-context evidence. Only a
  Provider Check carrying unsaved draft channel input remains a temporary
  connection probe without RequestRecord or wallet charging.
- `proxy` adapts the four public downstream protocols to direct execution and
  may use domain, service, transform, ingress, and persistence-facing evidence
  APIs. Lower layers must not depend back on it.
- `main.rs` is the process composition root. Its synchronous CLI dispatch runs
  help, `config example`, and `check config` before logging, Tokio, or global
  runtime configuration initialization. New service construction and shutdown
  ordering belong in `service/bootstrap` and `service/lifecycle`, not in leaf
  handlers.

### Formal model diagnostics

`cyder-domain::model_diagnostics` owns the closed entry/case registry,
applicability and bounded request/image counts. `service/model_diagnostics`
resolves the configured real consumer API Key, builds stateless PREVIEW and
PREPARE plans, and signs short-lived, process-local single-case credentials.
It does not call proxy code. `proxy/model_diagnostics` is the trusted execution
facade: it materializes bounded native protocol templates, selects an explicit
saved Provider/Model/API/credential target, then reuses the normal proxy,
governance, patch, transport, Evidence Finalizer/Writer, rating, and settlement
owners. The controller only performs Manager/same-origin checks and DTO mapping.

The frontend owns the ephemeral queue and has exactly three shared slots per
Provider page. AppState independently enforces three immediate-acquire permits;
the fourth case receives `MODEL_DIAGNOSTIC_BUSY`. There is no server job,
polling, recovery queue, retry, YAML setting, or additional supervisor task.
Every execute call runs one whole case; two-step tools and multi-turn history
remain server-side. Cancellation drops the request owner into the existing
Proxy cancellation path while already-created Evidence continues bounded
persistence. The diagnostic owner snapshots live transport timing before its
drop finalizer emits `CANCELLED`, so non-streaming, streaming, image, and
multi-step disconnects retain a valid terminal record. Case projection reports
request transport status, diagnostic assertion, and Writer persistence as
separate facts; billing is confirmed only for inserted/already-persisted
receipts. The one-to-one `request_diagnostic_context` row is committed with
the current V20 request graph, and normal request queries expose it as source
`ADMIN_DIAGNOSTIC`. See [`model-diagnostics.md`](model-diagnostics.md).

Business enums live only in `cyder-domain`; private local adapters in
`cyder-database` implement Diesel mappings without adding Diesel derives to the
domain types. Application-owned configuration loading, secret encryption and
startup rotation orchestration remain in `cyder-api`; the database crate
receives narrow configuration, secret-transform and ID-generation contracts.

### User sensitive-content protection

`cyder-domain::sensitive_content` owns the encrypted-payload business contract,
fixed preset catalog, validation/budgets, pure match/replace/restore core, and
closed SummaryV1. `cyder-database::sensitive_content` owns policy CAS, encrypted
envelope storage/rotation access, and immutable request-summary persistence; it
never decrypts. `cyder-transform::sensitive_content` owns the four wire-field
whitelists, raw-byte response projection and bounded semantic stream state.
`service/sensitive_content` owns AppState-local compiled snapshots, per-User
publication, Secret encryption, offline preview, four immediate CPU permits,
and owned-job cancellation/drain. It does not use Redis plaintext or add a
supervisor task. `controller/me` and `service/self_account` bind plaintext policy
access to the current browser User; no administrator API manages another User's
policy.

Conversation execution freezes the actual Evidence User and physical Provider.
After all Transform, Request Patch and Provider preparation, protection processes
the final owned JSON tree. The borrowed final request shape is validated again
before bounded serialization, actual upstream capture, and the unique dispatch.
Finite/stream transport captures original upstream bytes and observes native
usage before projecting/restoring supported downstream fields; capture and send
share the final restored bytes. Disabled/excluded warm policies bypass matching,
while invalid policies fail closed. Non-conversation operations do not load a
policy. Maps are request-owned and release through normal completion/cancellation;
response transport does not retain the full compiled policy.

Finalizer owns only the sealed safe SummaryV1, never a map or policy. Its
independent digest and presence/absence join the existing V20 graph and optional
model-diagnostic context in one Writer transaction and idempotency comparison.
The original V20 main canonical bytes/digest remain unchanged. Both self and
administrator details read the same immutable safe adjunct, with null for
historical absence. Shutdown drains owned protection work during the existing
RequestCleanup phase before persistence/database closure. See
[Sensitive content](sensitive-content.md) for exact coverage, limits, storage
disclosure, errors, and verification scope.

## Owner map

| Path | Owner and responsibility |
| --- | --- |
| `crates/domain/src` | `cyder-domain`: User ownership/governance, User Group access and Key-count policy, subordinate API Key, auth, provider/model, single-target Logical Model and its pure public-name Registry/impact contracts, request patch, Usage, cost/rating, FX, credit, Request Evidence, and shared ID contracts |
| `crates/database/src` | `cyder-database`: SQLite/PostgreSQL repositories, connection-scoped public-name state loading/final-state validation, private Diesel enum adapters/schema, atomic evidence persistence, immutable USD CostFact/backfill storage, runtime admission, and startup DB access |
| `crates/database/src/query_v2.rs` | Current request, component Usage/Cost, settlement, USD projection and bounded backfill read/write projections over the current graph |
| `crates/database/migrations` | One ordered 26-step SQLite/PostgreSQL chain: User foundation is step 17, User login is step 18, User console/Groups/Key policy is step 19, encrypted sensitive-content policy/request summary is step 20, fixed roles/User TOTP is step 21, epoch-2 personal statistics is step 22, durable operation audit is step 23, epoch-3 operations statistics is step 24, operations notifications is step 25, and the fixed statistics summary is step 26. Startup supports empty and contiguous supported 16- through 26-step sources; it applies pending versions transactionally and rejects other starts or non-contiguous registrations |
| `crates/domain/src/sensitive_content`, `crates/database/src/sensitive_content`, `crates/transform/src/sensitive_content` | Pure protection policy/core/summary; encrypted CAS and immutable adjunct transactions; protocol field access and bounded response restoration, respectively |
| `crates/database/tests` | Terminal schema, repository, capacity and dedicated PostgreSQL integration contracts; PostgreSQL cases require the explicit test database |
| `crates/transform/src` | `cyder-transform`: four-protocol request/response/stream transforms, unified IR, diagnostics, and transform quality contracts |
| `crates/transform/src/bin`, `crates/transform/benches` | Transform quality gate and development-only benchmark; neither depends back on `cyder-api` |
| `crates/object-store/src` | `cyder-object-store`: generic byte-transparent Local/S3 transport facade, safe Local implementation, S3 conditional/multipart/scan/probe behavior, and redacted errors |
| `server/src/config` | One `ConfigSpec`, typed defaults, deterministic YAML/environment merge and provenance, pure validation, redacted reports, reference rendering, path resolution, and serve-only path preparation; it never persists a default config snapshot |
| `server/src/cli.rs`, `server/src/main.rs` | Fixed single-binary command grammar and synchronous offline dispatch before logging/Tokio/global config; `main.rs` alone continues into serve composition |
| `server/src/logging.rs`, `server/src/logging/contract.rs` | Line-oriented structured event formatting, request observation scope, monotonic typed identities, strict Proxy event schemas, level dispatch, and the exactly-once request completion latch; not a persistence or production subscription layer |
| `server/src/service/admin` | Current Manager use cases for User/Key/wallet/plan, User Groups and Key-count policy, Provider/Channel, capability Models, single-target Logical Models, Request Patch, Pricing Schedules, Rate Cards and FX; controllers should call these services instead of assembling repository workflows |
| `server/src/service/user_model_access`, `server/src/service/user_keys`, `server/src/service/self_account` | Trusted current Group snapshot and admission fence; shared administrator/self Key commands with atomic policy enforcement; session-bound self read models and ownership checks |
| `server/src/service/sensitive_content`, `server/src/proxy/runtime/sensitive_content` | AppState-owned encrypted policy publication/cache, preview and bounded CPU/drain; final Conversation protection, request-local maps, response restoration and safe evaluation collection, respectively |
| `server/src/service/auth` | Shared three-role User-ID login, all-identity password/TOTP, session, current-subject and scoped User reauthentication owner; business services do not infer role from username or a browser token alone |
| `server/src/service/bootstrap` | `AppState` construction and dependency wiring |
| `server/src/service/provider_balance`, `server/src/service/account_balance` | Shared bounded current-Provider balance orchestration and Key-authenticated owning-User wallet snapshot read; neither owns generation routing, historical evidence, balance-result persistence, or a background worker |
| `server/src/service/lifecycle` | Fixed 13-task single-instance Supervisor, bind-time startup barrier, critical-fault signal, process shutdown phase/cause/deadline owner, Proxy request registry and dispatch fence, periodic-worker registry, and ordered owner-preserving shutdown |
| `server/src/service/http_server.rs` | Project-owned Hyper/Hyper-util accept and connection runtime; stops accept at draining, requests per-connection graceful close, and aborts/reaps remaining connections at force cancellation |
| `server/src/service/metrics` | Two explicit metrics domains: `MetricsService` owns persistent historical rollups/read models, while `metrics/process` owns the per-AppState current-process Prometheus Registry, typed recorders, bounded entity collectors, runtime snapshot projection, and exporter |
| `server/src/service/runtime` | Provider-key selection, Key credential lifecycle, User RPM/concurrency governance and wallet admission/settlement runtime, and memory/Redis adapters |
| `server/src/service/request_evidence` | Per-request evidence handle/finalizer and the sole bounded persistence writer |
| `server/src/service/artifact` | Request Artifact codec, business-key-to-`ObjectKey` adapter, capture/read workers, evidence, reconciliation policy, error projection, and lifecycle |
| `server/src/service/operation_audit` | Verified management actors, required durable admission and append-only known phases; business repositories own atomic COMMITTED, existing command owners retain execution and cancellation; current business scope governs read-only operation snapshots and associations |
| `server/src/service/catalog` | One trusted Provider/Channel/Model/Logical public-name and pricing runtime catalog, Memory/Redis cache adapters, current `r10407:` schema publication with retired-prefix cleanup, and fail-closed whole-Catalog and pricing publication |
| `server/src/service/fx_rate`, `rating_context`, `cost_analysis`, `cost_analysis/usd_backfill`, `credit_replenishment` | Active Rate Card, FX, deterministic rating, Cost Analysis/projection, bounded historical USD backfill, and credit application workflows; USD backfill remains owned by Cost Analysis and is not a new Supervisor task |
| `server/src/proxy/router` | Public protocol surface and route/method registration |
| `server/src/proxy/pipeline` | Authenticated admission and request execution coordination |
| `server/src/proxy/runtime/route_resolver` | Strict direct (`provider/model`) or exact Logical Registry (no `/`, base or derived suffix) resolution into one frozen public/base identity, physical target, selected Channel API, and Patch trace; no miss fallback or retry/fallback candidate graph |
| `server/src/proxy/runtime/materializer` | Upstream request materialization by operation and wire family, including the first exact unsupported-observability-Header filter |
| `server/src/proxy/runtime/executor` | Exactly-once upstream dispatch for the frozen plan |
| `server/src/proxy/runtime/transport` | Finite and streaming response transport, limits, cancellation, terminal visibility, and the final Header sanitizer immediately before real dispatch |
| `server/src/proxy/runtime/log_writer` | Terminal RequestRecord/evidence projection into the evidence service |
| `server/src/controller` | Fixed `/app`, `/api/auth`, `/api/me`, `/api/admin`, `/api/health`, `/api/ready` Web/Manager routes, authorization and response mapping, fixed `/metrics`, independent `/ai/account/balance`, and the real-wire Provider Channel Check adapter |
| `server/src/controller/portable_config` | Temporary authenticated `503 PORTABLE_CONFIG_UNAVAILABLE` boundary on the five original paths; no input extraction, package DTO, KDF, database orchestration, or restart latch |

The current relational schema is reached by the 26-step chain on SQLite and
PostgreSQL. Root/Version/Credential ownership, typed immutable Evidence, and
narrow rebuildable projections replace retired wide tables. Startup accepts
empty registration or the supported contiguous 16- through 26-step sources. Unknown,
unsupported intermediate, and non-contiguous registrations are rejected.
See [User console](user-console.md) and [User foundation](user-foundation.md)
for the maintenance and restore boundary.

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
   the independent fixed `GET /ai/account/balance` route, outside every public
   protocol family. `proxy::create_proxy_router` owns explicit `/openai`,
   `/anthropic`, and `/gemini` routes plus aggregate operations such as
   `/chat/completions`, `/responses`, `/messages`, and `/models` below `/ai`.
   The old `/responses/*` namespace is not mounted.
   When explicitly enabled, `controller::prometheus` mounts `GET /metrics` at
   the listener root, independently of `/app`, `/api`, `/ai`, Web authentication,
   and Proxy middleware. `controller::system` mounts `/api/health`
   and `/api/ready`; liveness is dependency-free, while readiness consumes only the
   Database Runtime probe and Evidence Writer lifecycle.
4. The proxy resolves either a direct name or one enabled Logical Model to one
   physical Model and one code-owned Channel API, freezes that request identity and operation
   plan, materializes one upstream request, dispatches at most once, then
   selects finite or SSE transport. Direct resolution and directory projection
   require the physical Model's `is_direct_access_enabled`; Logical resolution
   deliberately ignores that flag. Current User Group authorization requires
   a physical Provider/Model grant for direct names. Logical names require their
   own grant and pass through a target's silent denial, while explicit
   Provider/Model denial still blocks them. Independent hosted-image tools
   continue to require their own physical grant. Usage, Cost, credit, and upstream Artifact
   ownership remain physical.
5. Authenticated registered operations accumulate terminal facts through the
   request evidence handle. The finalizer resolves Artifact captures and submits
   exactly one sealed `EvidenceEnvelopeV20` graph to the bounded writer. V20
   carries the selected primary and optional hosted-image-tool components,
   Diagnostic V5 events, Usage V2, RatingContext V5, CostFact V6, Settlement V3,
   and four Artifact V4 manifests. Retained V17/CostFact V4 facts remain readable
   with their original digests and settled amounts; V18/V19/CostFact V5 have the
   same retained read boundary. The independently hashed SensitiveContentSummaryV1
   adjunct is sealed once and participates in the same transaction/reservation,
   without modifying that main graph digest or Diagnostic V5 semantics.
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
| 6 | `metrics_reconciliation` | `DEGRADABLE` |
| 7 | `cost_analysis_reconciliation` | `DEGRADABLE` |
| 8 | `fx_rate_refresh` | `DEGRADABLE` |
| 9 | `credit_replenishment` | `DEGRADABLE` |
| 10 | `credit_runtime_reconciliation` | `DEGRADABLE` |
| 11 | `manager_session_cleanup` | `DEGRADABLE` |
| 12 | `ops_event_evaluation` | `DEGRADABLE` |
| 13 | `ops_notification_delivery` | `DEGRADABLE` |


The operations evaluation and notification delivery owners are always registered
and resident. Empty or disabled channels leave delivery RUNNING and idle;
configuration changes do not restart either owner. Both use DEGRADABLE policy.
DRAINING closes automatic evaluation/claim and new operations management-command
admission. Already admitted command transactions remain owned through their
records. Operations cancellation and Join, including actual database cleanup,
precede Database Runtime closure and share the global shutdown deadline.
Unconfirmed network work retains its durable lease for finite UNKNOWN retry.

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
history. `/api/ready` first rejects every phase after `RUNNING`, otherwise performs
the R8.3 Database Runtime plus Evidence Writer accepting checks and then
rechecks the phase; no degradable task is added to readiness. `/api/health` remains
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
visibility, upstream outcome, User concurrency leases, and the unique
RequestRecord continue to be finalized by their existing owners.

Persistence shutdown is owner-driven and deadline-clamped in this order:
request cleanup, Artifact Reconciler, Artifact Writer, Evidence Finalizer,
RequestRecord Writer, Cost Analysis rebuilds, operations command/evaluation/
delivery owners, periodic workers, and Database Runtime. Each owner stops admission, returns a bounded completion/timeout/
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
Supervisor families have a hard ceiling of 77 additional series.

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

- `GET /api/health` does not receive `AppState`, probe a dependency, or perform
  async work. It always returns `200 {"status":"ok"}` while the process can
  serve the handler.
- `GET /api/ready` returns `200 {"status":"ok"}` only when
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

The public method/path declaration is `server/src/proxy/endpoint_contract.rs`;
`docs/protocol-compatibility.yaml` is validated against it, and
`docs/protocol-compatibility.md` is generated from that validated YAML by the
`compatibility_matrix` binary.

`XAI` and `NEW_API` extend the code-owned Channel registry to sixteen types,
while the four downstream and upstream wire families remain unchanged. xAI
hosted image tools freeze a local ACL/Rate Card Model identity without sending
that tool Model upstream; New API owns its deployment root and native image
output rules. Both run through the same current V20/Usage V2/Cost V6/Credit and
retained-upgrade boundaries. See [xAI and New API](xai-newapi.md).

## Historical Transform diagnostics read boundary

The terminal schema exposes immutable RequestRecord and Diagnostic V5
Transform facts as one historical read contract. `cyder-domain` owns the closed
read outcome, segment status, explicit severity, and pure request/segment
classifier. Atomic Evidence persistence writes the typed Diagnostic payload and
its narrow `request_transform_segment_projection` and
`request_transform_issue_projection` children. The database Transform reader
owns equivalent classification, fixed-window global and per-Channel-API aggregates,
Top Issue grouping, and the predicates reused by RequestRecord list filtering.
The single-request Transform and Timeline readers remain the sole owners of
diagnostic detail.

The read model distinguishes same-wire `NOT_REQUIRED`, observed normal
`LOSSLESS`/`PASSTHROUGH`, five persisted issue outcomes, and inferred
`EVIDENCE_INCOMPLETE`; a completely unreached request is counted separately and
does not become an outcome bucket. Global and per-Channel-API queries support only
the fixed 15-minute, 1-hour, 6-hour, and 24-hour half-open windows. Dashboard
uses the 1-hour global summary, while Provider Runtime embeds one compact signal
per current Channel API for its selected fixed window. Both surfaces navigate to the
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
Provider root. It participates in the aggregate revision CAS, but not
`ProviderVersion`; a configuration-only change does not
append historical state. The Manager batch service snapshots eligible enabled
Providers and credentials, compiles each Provider expression once, then re-reads
each credential before use. All concurrent batches share 16 permits, while each
Key gets a five-second deadline only after acquiring a permit. URL, auth type,
display currency, proxy choice, and expression come exclusively from the
Provider root configuration—Channel planning and generation request patches do
not participate.

The separate downstream `GET /ai/account/balance` path hashes the
presented current API Key and loads its current lifecycle plus owning User
wallet and projection in one SQL snapshot. It uses the existing lifecycle
dispatch fence but bypasses generation ACL, User RPM/concurrency admission,
routing, evidence, cost, settlement, and request logging. It cannot read
another User wallet and performs no mutation.

Both paths are request-driven, non-streaming, and `no-store`. They add no
supervised task, poller, retry/fallback path, Prometheus history, database result
table, or persisted error/time record. Provider results are held only by the
management console's in-memory Pinia session store. Exact external arithmetic
uses checked Decimal strings; the account route formats persisted picos directly
and exposes a JSON number only as a non-authoritative convenience field. See
[`docs/provider-balance.md`](provider-balance.md) for the operator contract and
the two OpenAPI documents.

## Channel generation policy and dedicated profiles

The current catalog contains sixteen channels and four upstream wire families.
DeepSeek owns Chat Completions, Responses and Messages; ClinePass owns Chat
Completions. CLIProxyAPI owns four Conversation APIs plus native generation and
edit; SiliconFlow owns Chat, Messages, synchronous Images, text Embedding, and
text Rerank. OpenRouter owns three Conversation APIs, one JSON Images route
that serves generation and edit, text Embedding, and text Rerank, and is the
only channel with a typed option set. OpenCode Zen is a per-instance channel
whose four Conversation entries publish no independent image or Utility
operation even where a reused request contract describes more operations.
Provider Config V2 requires an instance generation policy with a valid
enabled default and a unique disabled generation-API set. At least one
generation API remains enabled. Utility APIs are independent. The current
binary does not load an older Provider configuration schema.

Within one physical model, the planner excludes disabled and semantically
invalid candidates before ranking. It chooses a legal same-protocol API, then
the instance default, then the remaining minimum-loss candidate using explicit
channel priority to break ties. It freezes current Rules V6, the policy and
complete candidate proof before one dispatch; final validation or a remote failure
cannot trigger another API, model, channel or request. Type-switch preview
retains policy by request contract, reports cleared/default changes and requires
conflicts to be corrected before saving. Disabled APIs retain their Patch and
historical runtime rows.

xAI owns Responses, Chat, and synchronous JSON Images; New API owns four
Conversation wires, Images, Embedding, and Rerank under a required deployment
root. Hosted xAI image-tool model identity is local to ACL and Rate Card
selection and is never injected upstream. The [channel guide](xai-newapi.md)
states the image, Usage, diagnostic, and upgrade boundaries.

DeepSeek's three APIs, ClinePass Chat, CLIProxyAPI, and SiliconFlow have
dedicated request constraints, response validation, and Usage producers. Ordinary channel wire behavior remains
unchanged. ClinePass non-streaming validates `{ "data": <completion>,
"success": true }` and delivers the inner completion; its usage is observed
from `data.usage`. Platform failure and malformed content cannot become success.
Raw upstream Artifact includes the wrapper, while downstream Artifact contains
actual delivery bytes. ClinePass streaming uses independent flat SSE and never
runs the non-stream unwrap. Platform cost/routing metadata is not a pricing or
identity authority. Rate Card, CostFact and Credit keep their existing ownership.

See [DeepSeek and ClinePass](deepseek-clinepass.md) and the generated
[compatibility matrix](protocol-compatibility.md) for tested support, refusal,
historical-read and manual-account boundaries. Manager default detection remains
one simple non-streaming call to the instance's effective default API.
CLIProxyAPI deployment-root semantics, SiliconFlow's API root, image/Utility
contracts, internal Rate Card ownership, retained upgrade, and untested
real-upstream boundary are documented in [CLIProxyAPI and
SiliconFlow](cliproxyapi-siliconflow.md).

## Current evidence and cost boundary

`EvidenceEnvelopeV20` is the current immutable write contract. It freezes
the authenticated User ID and username alongside the subordinate Key. It owns the
RequestRecord, every frozen execution component, Usage V2 quantities and image
results, RatingContext V5, CostFact V6 components, CreditSettlement V3,
ordered Diagnostic Event V5 / Timeline V3, and up to four initial Artifact V4
manifests. The V20 receipt and normalized relational graph commit atomically.
The retained V17–V19 and CostFact V4/V5 relational graphs remain readable with their
original version identities and digests; no historical fact is rerated.

The USD ownership and operational rules are maintained in
[`docs/request-cost-usd.md`](request-cost-usd.md). Invariant highlights are:
the original-currency CostFact remains the source of truth, USD picos and FX
ratios stay exact, account settlement has its own readiness rules, a missing
USD valuation does not fail an otherwise admissible request, and historical
backfill appends only a matching immutable `cost_usd_fact`. Cost Analysis may
rebuild its derived USD columns, but it cannot rewrite RequestRecord, Evidence,
CostFact, credit, or USD facts.

`cyder-domain::statistics` owns time, filters and additive aggregate
invariants; `cyder-database::statistics` owns the rebuildable statistics
tables, immutable-source reconciliation, bounded keyset rebuild and snapshot
queries. Existing `MetricsService` and its fixed supervisor worker consume
transactional pending markers after terminal and USD commits. The marker is
durable, so a missed post-commit notification or restart does not lose work.
The worker polls each second and dispatches the shared bounded batch core:
at most 32 requests per batch, two accepted PostgreSQL batches in parallel,
and one SQLite batch. Each dispatch round stops accepting new work after five
seconds; accepted database callbacks retain their original owner until completion
or rollback. One current-process query cache is shared by
administrator statistics, personal Home, personal usage and historical
context, with 128 ready/in-flight keys, one-second TTL, two accepted backend
reads and a three-second response timeout. An accepted read retains its slot
until backend completion after timeout/cancellation; queued cancelled reads
never start and late results cannot repopulate cleared cells. The rollups are
read models and never own valuation, wallet debit or
ledger state. SQLite may use a separate WAL `NORMAL` pool only for rebuildable
projections; immutable Evidence and USD facts retain the primary durable pool.
The statistics API returns `BUILDING`, `LAGGING` or `READY` with pending count,
rebuild cursor and data-update time; see [Home and usage accounting](home-usage-accounting.md).

Step 26 preserves epoch 3 and all existing statistics projections. Within the
startup migration transaction it initializes only a new control row and 16 summary
shards, reading each marker/money source through primary-key pages of at most 500
narrow rows. Initialization failure rolls back the whole pending upgrade. A normal
restart validates the initialized structure without rescanning history; explicit
startup repair reuses the same initializer and advances generation without
rewriting source or financial facts. Database triggers maintain counts and
revision changes in the source transaction. PostgreSQL writers lock rebuild,
requests, and affected shards in a consistent order; SQLite retains IMMEDIATE
write transactions.

Daily operations state reads fold the fixed 16 shards in one SQL snapshot and
use indexed extrema for timestamps and coverage. They do not aggregate historical
marker or money tables. The shared request batch loads frozen sources once per
transaction, combines contributions by storage key, and writes bounded collections
with at most 900 binds, 256 rows, and 256 KiB per normal statement. A normal batch
retains at most 4 MiB of conservative staged payload; oversized legal single
requests keep their independent path. Cooperative one-second multi-request
budgets and bounded binary splits preserve rollback, idempotency, and accepted
owner drain; an executing SQLite statement is not forcibly interrupted by that
cooperative budget. The fixed 13 supervised tasks, read budgets, durability, and
financial ownership remain unchanged. See [statistics optimization](operations-statistics-optimization.md)
for measured benefits, repeated latency/RSS increases, and validation limits.

The personal whole-request usage repository binds a User subject in every
query and returns state, exact edges, totals, trend and both paged model
groupings in the same repeatable database snapshot. Its PostgreSQL read
transaction explicitly selects `REPEATABLE READ READ ONLY`; SQLite retains
the first-read WAL snapshot. Historical options use the same transaction
boundary for their count/page and immutable retained names, including revoked
Keys. Current authorization directories and current Logical targets do not
participate in historical aggregation or label selection. Personal usage and
context HTTP consumers authorize the live session before this shared cache
and include User/credential epoch and the exact resolved query in its key.
Their safe DTO omits global rebuild cursors, source IDs, valuation and cost.
Step 22 introduced personal epoch 2. Step 24 advances the one shared production statistics epoch to 3, adds eight operations projection tables and resets the rebuildable rollups and ingest/lifetime/rebuild state. Only these derived rows
rebuild; retained source, pricing, settlements and ledger facts remain immutable.
A whole request belongs to its frozen PRIMARY physical/Logical identity;
tool usage and actual debit follow that row without adding a second request.

`service/self_account` also projects User-owned credit/posted-ledger snapshots,
exact-call-name connection capabilities from the immutable Catalog and trusted
Group lease, and closed historical/current-query failure codes. Credit retains
soft-balance admission and actual settlement, uses stable posting-time keysets,
and exposes no operator reason/notes. Connection reads no Key/Secret, invokes
no Provider and grants no hosted-tool permission. The frontend pure generator
produces escaped text only; see [connection examples](connection-examples.md).
`safe_error` whitelists categories/actions rather than leaking internal or
Provider free text. The existing Metrics cache, database foreground owner and
fixed thirteen supervised tasks retain their boundaries.

Logical Model is a public-name and authorization aggregate, not a second
execution, pricing, or metering layer. The current aggregate uses one target,
capability policy, physical direct-access governance, four-protocol base/derived
directory and execution, and User Group Logical rules layered over physical
Provider/Model rules. A pure
domain Registry derives every family from current Logical, target Model,
Provider Channel, and Request Patch Variant projections; it adds no persistent
table, variant identity, ACL, or Evidence version. An incompatible Channel API
makes the projection unavailable, while `expose_in_models` affects only
directory projection.

Request Patch name-family mutations use the canonical Public Name Impact V2
projection. Preview is stateless; Apply recomputes the contract version,
SHA-256 fingerprint, and transaction's final Registry under the Catalog
mutation fence. Conflicts and stale previews roll back without side effects.

All execution-affecting Provider, Channel configuration, Model, Request Patch,
Rate Card binding, Logical, and lifecycle writers enter the same whole-Catalog
mutation fence before database work. A successful commit publishes exactly one
complete trusted snapshot; rollback/no-op republishes the authoritative prior
database state; an invalid startup Registry or publication failure remains
fail-closed for every Catalog reader until repairs remove the final diagnostic.
`r10407:` is the current cache namespace. Startup retires `r10608:`, `r102:`,
`r103:`, `r101:`, `r99:`, `r53:`, `r52:`, `r51:`, and `r315:` best-effort
without reading any as a fallback. User Group writes publish a separate trusted
access snapshot under their admission fence. Current Key credential mutations
use the shared Key command path; retained Key ACL rows do not authorize access.

Model discovery is an ephemeral administrator read under
`service/model_discovery`: code-owned Channel adapters use one saved compatible
credential or the ClinePass public catalog, fixed paths, bounded auxiliary HTTP,
one total deadline, and process/Provider admission permits. Network reads do
not hold Catalog mutation fences and create no persistent discovery session.
Default model import and limited batch commands use the existing owned admin
writer, recheck revisions and duplicates under Accounting/Catalog fences, and
commit each item independently. No-op creates no version; committed publication
failure returns the actual committed identity rather than claiming rollback.
SQLite profile persistence acquires its existing immediate write transaction
before reading the CAS snapshot, avoiding a deferred read-to-write lock upgrade;
PostgreSQL keeps its ordinary transactional path. No migration or supervisor
task is added.

`cyder-domain::cost::price_calculation` owns identity-free integer math,
rounding and price coverage. Production rating adapters attach their original
frozen identities and facts. `service/price_simulation` uses the same math and
effective price/schedule selection for saved model bindings or V3 drafts, with
trusted-generation checks and no business writes or upstream generation. The
frontend displays original-currency results and invalidates stale contexts;
it does not implement a second calculator. Personal history queries belong to
`cyder-database::query_v2::self_wallet_pricing`, bind the persisted User owner,
and project only frozen wallet-participating evidence through `self_account`.
See [Model management](model-management.md) for operation contracts and limits.

Pricing Schedule root/version persistence belongs to `cyder-domain::cost::pricing_schedule`
and `cyder-database::pricing_schedule`. A Rate Card V3 periodic version stores
default and alternate prices plus a `schedule_id`; it never embeds a copy of
the rules. `service/admin/pricing_schedule` owns Manager CAS publication and
cancellation. `service/catalog` fences pricing mutations, rejects stale cache
backfills, and publishes a trusted generation before new sends may proceed.
`rating_context` captures the Rate Card and the effective schedule version at
one `pricing_at`; `proxy/runtime/transport` rechecks the dispatch boundary.
The Evidence Writer persists the selected schedule version and digest in
`cost_component_schedule_ref` with CostFact V6 and CreditSettlement V3 in one
transaction. An already dispatched stream retains its frozen selection.
The read-only legacy schedule check scans every Rate Card version in one
database snapshot; its configuration-ready result is not permission to delete
historical conditions or skip in-flight request drain. See
[Periodic pricing operations](periodic-pricing.md).

Availability Explain is a static projection over exactly one already-published
trusted Catalog snapshot plus a trusted User Group snapshot for an identified
User.
The shared kernel is consumed by Manager Explain, the real route resolver, and
Models directory projection. It evaluates Logical state and Group access, target, operation,
selected Channel API, Request Patch plan, upstream operation, and protocol bridge, but never
selects Provider credentials, decrypts secrets, consumes governance capacity,
performs a health probe or network request, or persists an execution plan. A
mutating or stale Catalog/Group snapshot fails closed; `r10407:` is the only cache schema prefix read by this release.

At request time, an exact Registry lookup freezes the full requested Logical
name, base identity, suffix, physical target, selected Channel API, and evaluated
Patch plan. User Group authorization requires the Logical decision to allow
and the merged Provider/physical-Model decision to have no explicit denial;
a silent physical denial passes through only for that Logical call. A direct
name requires a physical grant and the direct-access flag. Independent hosted
image tools still require a physical grant, and physical grants do not grant
Logical names in reverse. A Registry miss never falls back to physical resolution, and a
request never re-evaluates live Patch state after the plan is frozen. Responses
retain the full public identity and Evidence V20 records both public and
physical facts.

The RequestRecord preserves requested Logical identity as immutable request-time evidence: Logical ID/name/revision, exact requested name, namespace, variant, and suffix remain alongside the physical Provider, Model, and Channel API. Terminal persistence splits request identity from timing, outcome, visibility, and error facts through the one-to-one `request_record_detail`. Cost Analysis builds narrow request-once projections from the current graph, reconciles bounded missing rows, and appends immutable USD V3 `VALUATION` and `WALLET_DEBIT` facts without rerating or rewriting source evidence. Retained USD V2 valuation facts remain readable.

Retry/fallback and multi-target routing are outside this boundary.

`ArtifactObjectKeyV1` remains a Request Artifact business contract in
`cyder-domain::request_evidence`. The application validates and maps it to the
generic `cyder_object_store::ObjectKey`; the transport crate neither derives nor
interprets RequestRecord or Artifact semantics.

Current writes use Usage V2, Rate Card V3, CostFact V6, Cost Analysis V2,
Credit Settlement V3 and Evidence V20. Retained Rate Card V2, Evidence V17–V19
and CostFact V4/V5 facts keep their historical interpretation; none bridge or
reinterpret the retired pre-R7 cost rows or DTOs. The new accounting policy,
three monetary measures and statistics read model are described in
[Home and usage accounting](home-usage-accounting.md).

## Approved structural exceptions

- `crates/database/src/schema/postgres.rs` and
  `crates/database/src/schema/sqlite.rs` are generated
  Diesel schema assets; review their generator/input changes instead of applying
  ordinary hand-written file-size rules.
- Current schema contract tests verify empty, R10.1, R10.3, R10.2,
  R10.6/R10.8, R10.4/R10.7, and R10.5/R10.9 registration prefixes plus transactional failure
  rollback. New
  repository behavior tests belong with the owning repository or in focused
  integration tests.
- `db_object!` expands dual-backend model modules. Its generated module
  visibility is an accepted macro boundary; do not add warning suppressions or
  broaden hand-written APIs to hide generated `unreachable_pub` noise.
- The frozen R10.1/R10.3 fixture independently verifies historical migration
  inputs; it is not a template for current business abstractions.
- `docs/protocol-compatibility.md` is generated output. Edit the canonical YAML
  or generator and regenerate it; never hand-edit the Markdown.

An exception is not permission to add new oversized modules, lint suppressions,
or compatibility shims. New exceptions require explicit review.

## Operations domains

`cyder-domain::operation_audit` owns the closed operation/Actor/target/phase contracts. Business repositories append COMMITTED in the same durable transaction as a mutation. `service/operation_audit` verifies admission, sensitive release and externally owned execution phases; its read model applies current business scopes and the SELF subject restriction. Ordinary Manager logs remain best effort. See [operation audit](operation-audit.md).

`cyder-domain::operations` owns fixed rules, observations, event transitions, bounded silence, delivery identity and finite retry. `cyder-database::operations` owns settings CAS, incidents, admission/outbox/attempt transactions, bounded evidence snapshots, keyset reads and physical-row retention. `service/operations` evaluates retained facts and existing runtime observations, handles commands and owns HTTPS Webhook/TLS SMTP senders. Two resident DEGRADABLE tasks occupy catalog positions 12 and 13; neither is a model probe or notification subscription service. Runtime observations remain read only. See [operations notifications](operations-notifications.md) and [reference monitoring assets](../deploy/observability/README.md).

Historical operations REQUEST and COMPONENT projections reuse the existing Metrics writer and the shared two-read/three-second/128-key cache. Current-process Prometheus counters do not replay those projections or persistent attempts. Million-scale data tests/verification are SKIPPED_NOT_REQUIRED; the fixed 100,000 capacity tier is separate from finite correctness gates.

## Retired capabilities

Do not restore old model-route candidates, request attempts, retry/fallback,
request replay or bundles, legacy alert/notification delivery, or the generic System
Config control plane from deleted DTOs, tables, settings, migrations, or UI.
Any future version needs a new explicit domain contract.

There is no native Ollama wire family or `/api/*` public route. Ollama uses an
ordinary `OPENAI_COMPATIBLE` Channel. There is also no RBAC, tenant, team,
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
