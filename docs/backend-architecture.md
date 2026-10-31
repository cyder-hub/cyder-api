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
  CostFact and settlement through the native V24 terminal graph. Diagnostic plans/results stay in memory; request_source marks formal calls. Only a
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
receipts. The root stores source `ADMIN_DIAGNOSTIC`; the ordinary V24 graph records reliable independent transform states and optional safe events. No diagnostic-context table, report, plan or queue is persisted. Only `system_setting` key `diagnostic.consumer_key_id` persists the admin selection; step 30 initializes it to null/revision 0, requiring reselection. See [`model-diagnostics.md`](model-diagnostics.md).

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
independent digest and presence/absence join the native V24 graph in one Writer transaction and idempotency comparison. The sensitive-content adjunct remains immutable; removal of diagnostic context does not remove this table or its ownership checks.
Only requests with real hit candidates and an applicable frozen policy persist the summary. Both self and
administrator details read the same immutable safe adjunct, with null for any absence; absence cannot prove protection was enabled or checked. Shutdown drains owned protection work during the existing
RequestCleanup phase before persistence/database closure. See
[Sensitive content](sensitive-content.md) for exact coverage, limits, storage
disclosure, errors, and verification scope.

## Owner map

| Path | Owner and responsibility |
| --- | --- |
| `crates/domain/src` | `cyder-domain`: User ownership/governance, User Group access and Key-count policy, subordinate API Key, auth, provider/model, single-target Logical Model and its pure public-name Registry/impact contracts, request patch, Usage, cost/rating, FX, credit, Request Evidence, and shared ID contracts |
| `crates/database/src` | `cyder-database`: SQLite/PostgreSQL repositories, connection-scoped public-name state loading/final-state validation, private Diesel enum adapters/schema, atomic evidence persistence, immutable USD CostFact storage and atomic terminal USD writes, runtime admission, and startup DB access |
| `crates/database/src/query_v2/current.rs`, `query_v2/v24` | Native V24 request/detail/tool/Artifact projections; parent pages and 512-row tool batches remain separate, saved owner P/W/U is authoritative |
| `crates/database/migrations` | One ordered 31-step paired chain. Steps1–30 are frozen, including historical 28/29 resets and the43/389 step30 boundary. Step31 converts no-tool Source30 to native V24 and reaches43/401/max30; Current31 restart validates without repeating conversion |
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
| `server/src/service/lifecycle` | Fixed10-task single-instance Supervisor, bind-time startup barrier, critical-fault signal, process shutdown phase/cause/deadline owner, Proxy request registry and dispatch fence, periodic-worker registry, and ordered owner-preserving shutdown |
| `server/src/service/http_server.rs` | Project-owned Hyper/Hyper-util accept and connection runtime; stops accept at draining, requests per-connection graceful close, and aborts/reaps remaining connections at force cancellation |
| `server/src/service/metrics` | Two explicit metrics domains: `MetricsService` owns fact-only historical read models and the shared QueryRead admission (two running, 128 accepted reads), while `metrics/process` owns the per-AppState current-process Prometheus Registry, typed recorders, bounded entity collectors, runtime snapshot projection, and exporter |
| `server/src/service/runtime` | Provider-key selection, Key credential lifecycle, User RPM/concurrency governance and wallet admission/settlement runtime, and memory/Redis adapters |
| `server/src/service/request_evidence` | Per-request evidence handle/finalizer and the sole bounded persistence writer |
| `server/src/service/artifact` | Request Artifact codec, business-key-to-`ObjectKey` adapter, capture/read workers, evidence, reconciliation policy, error projection, and lifecycle |
| `server/src/service/operation_audit` | Verified actors and one independent best-effort completed result; no audit admission, business-transaction attachment or release barrier. Current business permissions govern read-only snapshots and exact associations |
| `server/src/service/catalog` | One trusted Provider/Channel/Model/Logical public-name and pricing runtime catalog, Memory/Redis cache adapters, current `r10407:` schema publication with retired-prefix cleanup, and fail-closed whole-Catalog and pricing publication |
| `server/src/service/fx_rate`, `rating_context`, `cost_analysis`, `credit_replenishment` | Active Rate Card, FX, deterministic rating, pure Cost Analysis input/error contracts, and credit application workflows; terminal transactions own applicable USD, with no historical backfill or projection worker |
| `server/src/proxy/router` | Public protocol surface and route/method registration |
| `server/src/proxy/pipeline` | Authenticated admission and request execution coordination |
| `server/src/proxy/runtime/route_resolver` | Strict direct (`provider/model`) or exact Logical Registry (no `/`, base or derived suffix) resolution into one frozen public/base identity, physical target, selected Channel API, and Patch trace; no miss fallback or retry/fallback candidate graph |
| `server/src/proxy/runtime/materializer` | Upstream request materialization by operation and wire family, including the first exact unsupported-observability-Header filter |
| `server/src/proxy/runtime/executor` | Exactly-once upstream dispatch for the frozen plan |
| `server/src/proxy/runtime/transport` | Finite and streaming response transport, limits, cancellation, terminal visibility, and the final Header sanitizer immediately before real dispatch |
| `server/src/proxy/runtime/log_writer` | Terminal RequestRecord/evidence projection into the evidence service |
| `server/src/controller` | Fixed `/app`, `/api/auth`, `/api/me`, `/api/admin`, `/api/health`, `/api/ready` Web/Manager routes, authorization and response mapping, fixed `/metrics`, independent `/ai/account/balance`, and the real-wire Provider Channel Check adapter |
| `server/src/controller/portable_config` | Temporary authenticated `503 PORTABLE_CONFIG_UNAVAILABLE` boundary on the five original paths; no input extraction, package DTO, KDF, database orchestration, or restart latch |

Current SQLite/PostgreSQL uses31 registrations:43 business tables/401 columns,
maximum30, with core request/data/tool/Artifact columns30/28/26/14. Frozen
27/28/29/30 boundaries remain85/766,73/667,55/489 and43/389. Empty and exact
continuous16–30 prefixes run the pending chain atomically. Step31 requires an
empty Source30 tool table and validates saved per-request P/W/U participation;
incompatible sources fail without deleting history, rerating or posting money.
Only prefixes crossing28/29 apply their resets. Step30's intermediate cleanup
is also rolled back if a later step31 conversion fails.
Read the [current upgrade/recovery contract](database-refactor-phase3-upgrade.md)
before replacing a program; test evidence does not imply real deployment.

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
   exactly one sealed native V24 graph to the bounded writer. It contains
   saved Usage/Pricing V5 facts, exact valuation/cost/wallet/USD summaries,
   primary and optional hosted-tool shares, safe diagnostic events and four
   Artifact manifests. The Writer atomically commits graph, retained
   sensitive-content adjunct and at most one debit. Read dispatch explicitly
   supports retained22 and native23; historical JSON bytes are not rewritten.
6. `service/lifecycle` owns task registration, execution-state supervision,
   critical-fault notification, periodic workers, and the ordered drain of
   workers, request cleanup, Artifact work, evidence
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
| 6 | `fx_rate_refresh` | `DEGRADABLE` |
| 7 | `credit_replenishment` | `DEGRADABLE` |
| 8 | `credit_runtime_reconciliation` | `DEGRADABLE` |
| 9 | `manager_session_cleanup` | `DEGRADABLE` |
| 10 | `performance_log_writer` | `DEGRADABLE` |


The two former M13 owners are removed from registration, startup, shutdown and
health projections. No claim or delivery task is left idle behind a feature flag.
The other ten owners and their existing lifecycle authority remain. Standalone
`service/smtp` has no business consumer or resident task.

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
RequestRecord Writer, periodic workers, and Database Runtime. Each owner stops admission, returns a bounded completion/timeout/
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
database history. `MetricsService` separately reads retained immutable facts for historical statistics, without result caching or persistent rollup/reconciliation work.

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

`server/src/controller/system.rs` owns two anonymous, fixed-root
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
fallbacks, Artifact Writer, performance logging, Prometheus, Provider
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
output rules. Both run through the same current V24/Pricing V5/Credit and
retained-upgrade boundaries. See [xAI and New API](xai-newapi.md).

## Saved transform diagnostics

Each request has independent request/response statuses: NOT_EXECUTED,
PASSTHROUGH, CONVERTED, LOSSY, REJECTED, ERROR or UNKNOWN. Same protocol alone
proves neither passthrough nor byte equality. Transport failure/cancellation
cannot overwrite a reliable transform result. Observation failure is separate
from semantic loss and cannot invalidate legitimate request/financial evidence.

V24 optionally saves request/response event groups in `diagnostic_json` with
closed safe parameters, exact duplicate merging and fixed incomplete/unavailable
reasons. It adds no diagnostic-specific event/byte cap. Existing whole-request
resource protections remain. Historical V22's UNKNOWN/NULL observations retain
their meaning through step31's V24 conversion; no old context/projection is
copied or rebuilt. Conversion does not promise original explanation JSON bytes.

Request-list predicates filter the two ordinary status columns before SQL count
and pagination and do not load diagnostic JSON. Detail reads saved diagnostic
facts on demand; billing and Artifact bodies remain separate authorized reads.
Personal projections keep User ownership and omit internal transform/cost/Secret
facts. Old global Transform aggregates, Dashboard/Provider projections and their
two tables are removed. Current-process transform metrics and unrelated
statistics remain. See the [request API](openapi/manager-request-record.openapi.yaml)
and [upgrade contract](database-refactor-phase3-upgrade.md).

## Current balance-query boundary

Provider balance uses code-owned fixed strategies for DeepSeek/CNY,
OpenRouter/USD and SiliconFlow/CNY. Provider roots have no balance-config
column, URL or expression. Batch service snapshots eligible enabled Providers
and credentials, then rereads channel/lifecycle/credential state before use.
All batches share 16 permits and each credential has a five-second deadline
after admission. Each strategy owns its fixed URL, Bearer authentication and
checked response parser; `use_proxy` comes from the current channel configuration.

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

The immutable write/read contract is native Evidence V24. It freezes actual
User, subordinate Key/Credential and physical/Logical identities. The root,
primary and zero/one/many actual tool rows, Artifact metadata, saved Usage/Pricing
V5 explanations, owner P/W/U and participation/usage/pricing flags, sensitive
adjunct and at most one actual COST_DEBIT commit atomically with stable request
idempotency. Cost projects P/U only for included owners; wallet projects W/U
only when W>0. W=0 never imports positive U into wallet totals, while W>0/U=0
remains real. Tools merge compatible already-rounded facts; request totals never
subtract tool amounts or rerate. V22/V24 decoding is confined to frozen source
verification and step31; normal readers/writers accept24 only.

USD picos and rational FX inputs remain exact. Every model dispatch freezes one
committed effective USD/CNY fact; absence blocks dispatch in all four modes.
Pricing gaps, unknown quantities and incomplete settlement retain their known
amounts and explicit coverage; no current price/FX synthesis, rerating, later
USD backfill or extra debit repairs historical evidence. See
[USD ownership](request-cost-usd.md) and [usage accounting](home-usage-accounting.md).

`cyder-domain::statistics` owns time, filters and aggregate invariants; `cyder-database::statistics::facts` owns snapshot queries and bounded exact folding of retained immutable sources. One shared QueryRead executor admits two backend reads and 128 accepted reads (including running reads) across management and personal statistics/records. Its total startup-configured budget defaults to 300 seconds. Backend ownership and permits survive caller cancellation until actual database completion/drain. There is no query cache, statistics worker, projection pool, pending marker, rebuild or USD backfill.

Historical steps1–30 remain immutable. Step30's43/389/max30 boundary preserves
Source29 facts except its approved diagnostic/audit/notification state. Step31
converts explanations/ordinary columns to V24 and reaches43/401/max30, preserving
wallet, ledger, session, Secret and body ownership. Historical28/29 resets apply
only when crossed; Current31 restart performs no conversion or reset.

`service/self_account` also projects User-owned credit/posted-ledger snapshots,
exact-call-name connection capabilities from the immutable Catalog and trusted
Group lease, and closed historical/current-query failure codes. Credit retains
soft-balance admission and actual settlement, uses stable posting-time keysets,
and exposes no operator reason/notes. Connection reads no Key/Secret, invokes
no Provider and grants no hosted-tool permission. The frontend pure generator
produces escaped text only; see [connection examples](connection-examples.md).
`safe_error` whitelists categories/actions rather than leaking internal or
Provider free text. The shared QueryRead executor, database foreground ownership and fixed ten supervised tasks retain their boundaries.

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
`price_v4:` is the current cache namespace. Startup retires `r10407:`, `r10608:`, `r102:`,
`r103:`, `r101:`, `r99:`, `r53:`, `r52:`, `r51:`, and `r315:` best-effort
without reading any as a fallback. User Group writes publish a separate trusted
access snapshot under their admission fence. Current Key credential mutations
use the shared Key command path; old Key version/ACL tables are absent in Current.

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
effective price/schedule selection for saved model bindings or V5 drafts, with
trusted-generation checks and no business writes or upstream generation. The
frontend displays original-currency results and invalidates stale contexts;
it does not implement a second calculator. Personal history queries belong to
`cyder-database::query_v2::self_wallet_pricing`, bind the persisted User owner,
and project only frozen wallet-participating evidence through `self_account`.
See [Model management](model-management.md) for operation contracts and limits.

Pricing Schedule root/version persistence belongs to the domain and database
pricing-schedule owners. Calendar versions contain schema-1 JSON; Rate Card V5
versions contain price JSON with an independently bound `schedule_id`. Root
revision provides CAS; time and cancellation select effective versions, with no
publication sequence or current-version pointer. Catalog fences publication;
The frozen pricing input captures both effective versions at one `pricing_at`, and the
proxy rechecks before dispatch. Writer atomically persists schedule lineage with
the native V24 request/financial graph. A dispatched stream retains its frozen selection. Current
V2 execution and the legacy schedule-check route are closed; approved Source
conversion/discard rules belong only to migration 28. See [periodic pricing](periodic-pricing.md).

Availability Explain is a static projection over exactly one already-published
trusted Catalog snapshot plus a trusted User Group snapshot for an identified
User.
The shared kernel is consumed by Manager Explain, the real route resolver, and
Models directory projection. It evaluates Logical state and Group access, target, operation,
selected Channel API, Request Patch plan, upstream operation, and protocol bridge, but never
selects Provider credentials, decrypts secrets, consumes governance capacity,
performs a health probe or network request, or persists an execution plan. A
mutating or stale Catalog/Group snapshot fails closed; `price_v4:` is the only cache schema prefix read by this release.

At request time, an exact Registry lookup freezes the full requested Logical
name, base identity, suffix, physical target, selected Channel API, and evaluated
Patch plan. User Group authorization requires the Logical decision to allow
and the merged Provider/physical-Model decision to have no explicit denial;
a silent physical denial passes through only for that Logical call. A direct
name requires a physical grant and the direct-access flag. Independent hosted
image tools still require a physical grant, and physical grants do not grant
Logical names in reverse. A Registry miss never falls back to physical resolution, and a
request never re-evaluates live Patch state after the plan is frozen. Responses
retain the full public identity and Evidence V24 records both public and
physical facts.

The request root binds immutable Logical/physical model and Provider versions,
actual User and subordinate Key/Credential. `request_record_data` saves native
usage/pricing JSON and exact summaries; `request_record_tool` holds hosted-tool
shares. These historical associations never fall back to current configuration.
Cost Analysis and statistics read retained facts directly; there is no USD
rebuild/backfill or later debit. Frozen Source tests preserve older meanings.

Retry/fallback and multi-target routing are outside this boundary.

`ArtifactObjectKeyV1` remains a Request Artifact business contract in
`cyder-domain::request_evidence`. The application validates and maps it to the
generic `cyder_object_store::ObjectKey`; the transport crate neither derives nor
interprets RequestRecord or Artifact semantics.

Current writes use native Evidence V24 and Pricing V5 JSON facts. The four
accounting modes remain independent wallet/cost switches. New model scenes
default to `COST_ONLY` without a card; missing prices remain Unknown. Source 28
modes/cards survive steps 29/30/31. Only an upgrade crossing historical 28 applies
its `VALUATION_ONLY`/no-card reset. Every dispatch needs a committed effective
USD/CNY fact; initialize it through management. None adapts retired pre-R7
cost rows or DTOs. See [usage accounting](home-usage-accounting.md) and
[phase-three upgrade](database-refactor-phase3-upgrade.md).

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

`cyder-domain::operation_audit::records` owns closed action/result/target and
typed detail contracts. Selected business owners capture actual changes and
receipts, then `service/operation_audit` attempts one independent insert.
Construction/storage failure warns safely and leaves the real result intact.
There are no start/end phases, parent operations, release barriers, retries,
startup settlement or audit worker. Current permissions filter before count,
pagination and associations. See [operation results](operation-audit.md).

The M13 operations notification domain and both resident owners are retired.
Shared OperationsRead/statistics, Evidence post-commit notifications and other
runtime owners remain. An internal standalone TLS SMTP transport has no current
consumer. See [retirement](operations-notifications.md) and
[external monitoring assets](../deploy/observability/README.md).

Historical operations REQUEST and COMPONENT views read immutable facts through the shared two-slot/128-waiter executor and configured 300-second default budget. Current-process Prometheus counters do not replay history or persistent attempts. Million-scale data tests and the prior capacity matrix are SKIPPED_NOT_REQUIRED; focused bounded correctness gates remain.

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

## Facts-only reads and performance files

`crates/database/src/statistics/facts` owns read-only bounded aggregation over retained request, usage, cost, saved USD and posted wallet facts, including frozen historical labels and integer quality histograms. Each query uses one database snapshot, exact wide integer sums and explicit missing-money coverage. `MetricsService` shares two executing slots and 128 accepted reads (including running reads) across management/personal statistics and record reads; the startup-only `query_read.timeout_seconds` defaults to 300 and explicit YAML wins. Cancellation/deadlines retain backend ownership until actual completion; no query-result cache, summary writer, rebuild or USD scan remains.

The User-owned `credit_account` and actual posted transactions remain authoritative wallet facts; current runtime caches use `credit_balance:v3`. Both old Transform projections/read aggregates are removed. Native V24 commits independent owner P/W/U and flags atomically with the request/financial graph. Statistics, including current/analysis/options, read ordinary columns only: no JSON, JSON length, current FX or rerating. Primary/tool scans are independently bounded at512 rows, exact ranking accumulates at most100 selected groups, and tools never add a primary request count.

`service/performance_log` owns bounded JSONL collection, supervised `performance_log_writer`, file rotation/retention and one admin export. These files are observations and can lose data; they are separate from business evidence and audit. See [performance logs](performance-logs.md). Business pages load on entry/filter/page/save and explicit refresh; idle/visibility changes do not poll business data.
