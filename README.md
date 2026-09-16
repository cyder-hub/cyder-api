# Cyder API

Cyder API is a single-admin LLM gateway built with Rust and Vue. It sits between downstream callers and upstream model providers, handling protocol translation, API key governance, runtime operations, and RequestRecord evidence.

The project is already suitable for:

- self-hosted usage by one administrator
- issuing multiple downstream API keys with governance limits
- proxying multiple upstream providers behind a unified gateway
- operating the system through a management console

It is not yet a fully mature high-availability gateway. Before 1.0, the focus is a small, stable direct-routing core, manager-auth hardening, transform quality, and removal of legacy contracts. Retry/fallback, replay, and proactive alerting require new designs and are intentionally absent from the current baseline.

## Current Product Position

This repository should be understood as:

- a single-admin LLM gateway
- not a multi-tenant SaaS platform
- not a user self-service portal
- not an RBAC/team/workspace product

If you are making roadmap decisions, prioritize:

- gateway stability
- routing and upstream resilience
- observability and debugging
- API key governance
- usage visibility, rate-card governance, cost analysis, and credit operations

Do not prioritize multi-tenant account systems unless explicitly required.

## What Already Exists

Current code already provides:

- four public downstream protocol families: OpenAI, Responses, Anthropic, and Gemini
- four upstream wire families: OpenAI, Responses, Anthropic, and Gemini
- Ollama deployments connect through the ordinary `OPENAI_COMPATIBLE` Source recipe; native Ollama endpoints are not a Cyder gateway contract
- deep request/response transformation, including streaming, tool calls, reasoning, and multimodal content
- provider, model, and downstream API key management
- single-target Logical Model management with renameable base names, dynamically inherited suffix families, strict public-name uniqueness, independent API key ACL, four-protocol directory/execution, and one frozen physical target per request
- API key governance: expiry, RPM, concurrency, and daily/monthly request and token quotas
- immutable UsageFact evidence for supported billable operations
- versioned Rate Cards, FX and promotion inputs, immutable CostFacts, cost analysis, and credit-account monetary governance
- provider runtime aggregation and operational status views
- optional current-process Prometheus/OpenMetrics export at fixed root `/metrics`
- minimal `/ai/health` liveness and Database/Evidence-aware `/ai/ready` readiness
- an explicit unsupported tracing boundary that strips `traceparent`, `tracestate`, and `baggage` before upstream dispatch
- request patch rules with inheritance, conflict detection, and runtime trace
- request-level log persistence with status, timing, and token summaries
- dashboard, provider runtime, record, and API key management pages
- manual, session-only Provider balance queries plus a read-only downstream API Key account-balance endpoint

R7.1 deliberately removed the legacy Cost Catalog, pricing/rating/ledger
runtime, monetary API-key budgets, request cost snapshots, Manager contracts,
and frontend cost surfaces. R7.2—R7.6 then rebuilt UsageFact, Rate Card,
CostFact, Cost Analysis, and Credit Account capabilities from explicit new
domain contracts; none reads, adapts, or exposes a legacy cost fact.

## Tech Stack

### Backend

- Rust 1.89+
- Axum
- Tokio
- Diesel
- SQLite / PostgreSQL
- Reqwest

### Frontend

- Vue 3
- TypeScript
- Vite
- Pinia
- Vue Router
- Tailwind CSS 4
- `reka-ui`

## Repository Layout

### Backend

- `crates/domain`: `cyder-domain` business contracts, invariants, and shared IDs
- `crates/database`: `cyder-database` persistence models, repositories, runtime, and Diesel schema
- `crates/transform`: `cyder-transform` protocol decoding/encoding, unified IR, streaming projection, diagnostics, and quality tooling
- `crates/object-store`: `cyder-object-store` byte-transparent Local/S3 transport contracts and implementations
- `crates/database/migrations`: SQLite and PostgreSQL migrations
- `crates/database/tests`: focused migration integration contracts
- `server/src/controller`: management API endpoints
- `server/src/proxy`: gateway request path, routing, auth, proxy execution, logging
- `server/src/service`: application services, app composition, runtime state, evidence, Artifact policy/adapters, and request patch resolution

See [Backend Architecture](docs/backend-architecture.md) for dependency direction, module ownership, request-path entry points, approved structural exceptions, and retired capabilities.

### Frontend

- `front/src/pages`: management console pages
- `front/src/components`: shared components and UI primitives
- `front/src/services`: API access and auth helpers
- `front/src/store`: Pinia stores and shared types
- `front/src/router`: route definitions and auth guard

### Workspace Utilities

- `justfile`: optional local shortcuts for dev/build/test
- `task`: internal analysis and planning notes

## Local Development

### Requirements

- Rust toolchain with Cargo
- Node.js 24+
- npm
- `just`, only for optional human-operated local shortcuts

### Configuration

Cyder has exactly three configuration layers, from lowest to highest priority:

1. strongly typed defaults compiled into `cyder-api`
2. one selected YAML file: `${CYDER_DATA_DIR}/config/config.yaml`, or the file
   named by `CYDER_CONFIG_PATH`
3. the six allowlisted configuration environment variables listed below

`config.example.yaml` is generated from the same in-code specification as the
loader. It is documentation, not a runtime source. The retired
`config.default.yaml` and repository-root config files are not read, migrated,
refreshed, warned about, or deleted. Retired override files also never
participate in loading; normal service startup warns if they remain in the
selected data directory so an operator can move any needed settings.

Create a local development config explicitly:

```bash
mkdir -p .cyder/dev/config
cargo run --locked -p cyder-api -- config example > .cyder/dev/config/config.yaml
chmod 0600 .cyder/dev/config/config.yaml
```

Replace every `REPLACE_*` placeholder. Both `jwt_secret` and
`secret_encryption.encryption_key` are required before serving:

```bash
openssl rand -base64 48
openssl rand -hex 32
```

The reference is rendered for the release data root. When copying it for the
debug path above, remove its explicit `db_url` entry to use the derived
`.cyder/dev/db/cyder.sqlite` default, or replace that entry with the intended
local SQLite path.

Write each generated value only into the corresponding YAML field; neither has
an environment-variable or generated fallback. Changing `jwt_secret` is a hard
cutover that invalidates all Manager sessions. For encryption-key rotation,
put the new key in `secret_encryption.encryption_key`, retain the old key in
`previous_encryption_key`, restart successfully, and only then remove the
previous key.

Validate before startup, then serve:

```bash
cargo run --locked -p cyder-api -- check config
cargo run --locked -p cyder-api -- check config --format json
cargo run --locked -p cyder-api -- serve
```

The single product binary exposes the same fixed command tree:

```text
cyder-api                 # equivalent to `cyder-api serve`
cyder-api serve
cyder-api check config [--format human|json]
cyder-api config example
cyder-api --help
```

`check config` returns `0` for a valid configuration, including one with
warnings; `1` when configuration cannot start; and `2` for CLI usage or an
internal checker failure. It reports winning sources, unknown/ignored/retired
fields, local path facts, repair guidance, and a redacted effective config.
Unknown YAML fields are warnings; recognized invalid values and retired fields
are errors.

The checker is strictly read-only and does not initialize logging, Tokio
services, the database, Redis, S3, Provider clients, proxy clients, routers,
workers, listeners, or readiness probes. It performs no network reachability or
credential checks. A successful report therefore proves only local
configuration composition and validation, not that any external dependency is
reachable.

When the path-control variables are unset, debug builds derive their data root
from `<repo>/.cyder/dev` and release builds derive it from `/data/cyder`.
`CYDER_DATA_DIR` selects another data root; `CYDER_CONFIG_PATH` selects only the
base YAML file and does not relocate SQLite or Artifact data. Keep data and
config directories accessible only to the service account (normally mode
`0700`) and Secret-bearing YAML mode `0600`.

The local data directory is git-ignored and normally contains:

- `.cyder/dev/config/config.yaml`, when explicitly created
- `.cyder/dev/db/cyder.sqlite`
- `.cyder/dev/artifacts`, the managed Local request Artifact root
- `.cyder/dev/tmp`

Configuration is startup-only. Change the selected YAML or an allowlisted
environment variable, validate it, and restart the server.

Important config areas include:

- server bind settings: `host`, `port`, `base_path`
- manager auth: initialize the password in Web Bootstrap; configure a 32-byte-or-longer `jwt_secret` and an exact `manager_auth.browser_origin` for non-loopback browser access
- trusted reverse proxies: `client_identity` (empty trust list by default)
- database: `db_url`
- downstream secret handling: `secret_encryption`
- proxy request behavior: `proxy_request`
- bounded RequestRecord persistence: `evidence_writer`
- bounded Local request and finite-response Body capture: `request_artifact`
- provider governance: `provider_governance`
- cache: `cache`, optional `redis`

Current built-in database backends are SQLite and PostgreSQL; other database URL schemes are not supported.

Default `base_path` is `/ai`.

### Balance Queries

The management console can store an optional five-field balance-query
configuration on the current Provider root and manually query every eligible
Provider credential in one bounded batch. This configuration is current state,
not ProviderVersion history; results remain only in the current browser
session and are never persisted. Downstream callers can independently read
their own settled credit-account balance at `GET
{base_path}/account/balance` with their issued Bearer API key. That read does
not consume generation governance or create request, usage, cost, credit, or
Evidence facts.

See [Provider and API Key balance queries](docs/provider-balance.md) for the
five fields, restricted Decimal expression language, DeepSeek/OpenRouter/Cyder
examples, concurrency and timeout semantics, exact-money rules, errors,
Portable behavior, and migration rollback boundary.

### Logical Models

R5.1—R5.4 provide a single-target Logical Model namespace for stable downstream
names. Names containing `/` remain direct `provider/model` requests; valid names
without `/` resolve only through the exact Logical public-name Registry and
never fall back to a physical Model. Each Logical Model has one physical target,
its own `LOGICAL_MODEL` API-key ACL scope, and a monotonic revision. Its public
family contains the base name plus every configured suffix inherited from the
target Model's declared Sources. The family is computed from existing
configuration—there is no suffix/Registry table, variant binding, or extra ACL.
Disabled or temporarily unavailable Sources still reserve names;
`expose_in_models` controls directory visibility, not exact executability or
ownership.

The four public protocols resolve the same Registry. A derived request freezes
the full requested name, base Logical identity, suffix, physical Model, Selected
Source, and evaluated Patch plan before dispatch. The Logical ACL covers both
base and derived names without adding Provider/Model ACL checks. Only entries
that are exposed and executable for the protocol-selected Source enter its
Models directory. Responses retain the full requested Logical name, while
upstream requests, UsageFact, CostFact, credit settlement, upstream Artifacts,
and Evidence V12 keep the physical execution facts. R5.3 does not introduce an
Evidence V13 or a second execution path.

R5.4 adds a read-only Availability Explain for every base/derived public name
and applicable protocol/operation cell. It evaluates the same trusted Catalog
snapshot, Logical ACL, Source selection, Patch plan, upstream operation, and
protocol bridge used by the real resolver and Models directories. The optional
API-key overlay is also read-only. Explain never selects or decrypts a Provider
credential, consumes governance capacity, probes runtime health, sends a
network request, or persists a trace; stale Catalog or API-key snapshots fail
closed.

Every physical Model also has `is_direct_access_enabled`, defaulting to true and
independent of `is_enabled`. Closing direct access removes and rejects the base
`provider/model` name and all of its physical Request Patch suffixes before
credential use, but does not prevent that Model from serving as a Logical
target. The Manager can quick-publish a Model under its default or an explicit
Logical name. An existing same-target name is an exact no-op; a different target
requires a server-owned impact preview and revision/fingerprint-checked apply.

Logical, Model, and Provider deletion use preview/apply lifecycle endpoints.
Confirmed Model/Provider deletion atomically includes owned or targeted Logical
Models, their ACL rules, and active dependent configuration while preserving
historical Request, Usage, Cost, credit, and Artifact evidence. A stale preview
returns `1213 / LIFECYCLE_STATE_CONFLICT` without writes. A `1202` response means
the database committed but runtime publication is fail-closed, so clients must
refresh and must not replay the mutation. Ordinary unconfirmed Model/Provider
deletion still returns `1212 / LOGICAL_MODEL_TARGET_IN_USE` when a live Logical
reference exists. Lifecycle V2 embeds the public-name impact. Logical rename,
Model Source Config replacement, destructive Source/Model Request Patch changes,
and Source deletion use strict public-name Preview/Apply contracts; Apply
recomputes the same canonical projection in the database transaction and rejects
a stale fingerprint with `1214` without writes. A destructive legacy mutation
entry returns `1215` instead of bypassing Preview/Apply.

The Manager UI route is `/ai/manager/ui/logical-model`. It exposes the DB-backed
Registry report, safe diagnostics, family provenance, and explicit rename.
Base CRUD, quick publish, rename/target-switch preview/apply, and Logical
deletion are documented in
[`docs/openapi/manager-logical-model.openapi.yaml`](docs/openapi/manager-logical-model.openapi.yaml);
Model Source Config, Source/Model Patch governance, Provider Source deletion,
direct fields, and deletion lifecycles are in
[`docs/openapi/manager-provider.openapi.yaml`](docs/openapi/manager-provider.openapi.yaml).
The Logical OpenAPI also defines
`GET /ai/manager/api/logical_model/{id}/availability` at version
`1.0.0-pre.8`. RequestRecord list/detail now expose immutable requested Logical
identity independently from physical execution, with the three bounded URL
triplets stored in an immutable one-to-one child. Cost Analysis supports
current Logical ID, exact historical Logical name, namespace, and tagged
Logical grouping while continuing to rate only UsageFact/CostFact physical
evidence. Schema upgrades clear these projections into an explicit
rebuild-required state; rebuild is never an implicit read-side action.
Retry/fallback and multi-target routing remain later-stage contracts without
disabled placeholders.

### Proxy Request Identity

Every request under the four public proxy prefixes—`/ai/openai/*`, `/ai/responses/*`, `/ai/anthropic/*`, and `/ai/gemini/*`—receives a gateway-owned canonical request identity:

- Cyder always generates `X-Request-ID` as a lowercase, hyphenated UUID v4 at the outer proxy boundary.
- A caller-provided `X-Request-ID` is ignored. It cannot become the canonical identity or override the response, upstream request, structured events, or RequestRecord.
- A caller may instead send one `X-Client-Request-ID`. It is accepted only when it is 1–64 ASCII characters from `[A-Za-z0-9._:-]`. Empty, unsafe, overlong, non-UTF-8, or repeated values are ignored without logging the rejected value.
- A valid client ID is echoed in `X-Client-Request-ID` and stored as an optional, non-unique troubleshooting field. It is caller-provided and must never be treated as identity, authentication, authorization, or trusted evidence.

The canonical ID is returned on success, authentication and client-identity errors, proxy-prefix 404/405 responses, and CORS preflight responses. It is sent to the selected upstream as `X-Request-ID`, included in structured events, and becomes the public key of a RequestRecord only after downstream API-key authentication succeeds for a registered operation. Authentication, route/extractor, and client-identity failures do not create RequestRecords. `X-Client-Request-ID` is never sent upstream. Manager, System, the base `/ai` fallback, and unknown `/ai/ollama/*` routes are outside this identity layer.

Request Patch Create and Update reject `x-request-id`, `x-client-request-id`,
`traceparent`, `tracestate`, and `baggage`; runtime validation also prevents a
persisted legacy rule from bypassing that boundary. Client-supplied values for
the three tracing Headers are accepted at ingress but silently removed during
upstream materialization and again immediately before dispatch. They are not
parsed, logged, recorded, returned, or exported. Cyder 1.0 does not implement
W3C Trace Context or OTLP. Upstream response headers named `x-request-id` or
`x-client-request-id` also cannot override the gateway response. The Record
page displays and copies the gateway ID, shows the optional caller ID
separately, and filters both values by exact match. Request IDs are evidence
keys, not metric labels or W3C Trace IDs. Protocol error bodies include the same
canonical ID only where the downstream contract requires it: Anthropic at
`request_id`, and Gemini in `google.rpc.ErrorInfo.metadata.request_id`.

Structured request events enrich that identity monotonically with stable API
Key, Logical Model, Provider, physical Model, Upstream Source, and Provider API
Key IDs as those facts form. `proxy.request_completed` is the only terminal log
event; `proxy.http_response_ready` is non-terminal for streaming responses.
Missing identities are omitted, never filled with placeholders. The exact 11
strict event schemas, terminal levels, data-minimization rules, Manager event
semantics, and troubleshooting workflow are documented in the
[Observability Contract](docs/observability.md).

### RequestRecord evidence and operations

R4.1 is an intentionally destructive SQLite/PostgreSQL boundary. It removes the old `request_log` table and its ingestion marker, creates the immutable `request_record` contract, and clears derived request metrics so old and new facts cannot mix. It does not migrate or backfill historical request rows. Provider/model/Source/API-key configuration, governance rollups, Manager auth data, and Request Patch rules are retained. Back up the database before upgrading if pre-R4.1 request history is needed outside Cyder.

R4.3 is a second deliberate pre-1.0 evidence boundary. Because V1 receipts cannot authenticate an event set, the SQLite/PostgreSQL migration clears existing RequestRecords, V1 receipts, derived request metrics, and API-key daily/monthly rollups instead of guessing or backfilling diagnostics. Provider/model/Source/API-key configuration, Manager auth data, and Request Patch rules remain. Back up any evidence or rollups that must survive this upgrade.

R4.4 is a third deliberate pre-1.0 evidence boundary. Event V1 and receipt v2 cannot describe or authenticate the new Transform evidence, so its SQLite/PostgreSQL migration again clears RequestRecords, diagnostic events, receipts, derived request metrics, and API-key daily/monthly rollups rather than converting partial history. The same provider/model/Source/API-key configuration, Manager auth data, and Request Patch rules remain. Back up any request evidence or rollups that must survive this upgrade.

R4.5 is a fourth deliberate pre-1.0 evidence boundary. Envelope V3 and receipt v3 cannot authenticate request Artifact manifests, so the SQLite/PostgreSQL migration clears existing RequestRecords, diagnostic events, receipts, derived request metrics, and API-key daily/monthly rollups. It adds the fixed typed request Artifact metadata table and receipt v4 without converting or backfilling historical request evidence. Provider/model/Source/API-key configuration, Manager auth data, and Request Patch rules remain. Back up any request evidence or rollups that must survive this upgrade.

R4.6 is a fifth deliberate pre-1.0 evidence boundary. Artifact schema v1, Envelope V4, and receipt v4 cannot describe finite response Artifacts or actual response facts, so the SQLite/PostgreSQL migration clears RequestRecords, diagnostic events, Artifact rows, receipts, derived request metrics, and API-key daily/monthly rollups rather than guessing or backfilling. Provider/model/Source/API-key configuration, Manager auth data, and Request Patch rules remain. Managed objects left by the database cutover are not deleted by the migration; the existing orphan reconciler reclaims them only after its grace and authoritative absence checks.

R4.7 is a sixth deliberate pre-1.0 evidence boundary. Artifact schema v2, Envelope V5, and receipt v5 cannot describe readable stream prefixes, so the SQLite/PostgreSQL migration clears request-derived evidence and rollups, adds `PARTIAL` plus seven closed reasons, and switches atomically to Artifact schema v3, `EvidenceEnvelopeV6`, and receipt v6. Governance and manager configuration remain; managed Local objects are left for the existing orphan reconciler rather than deleted by the migration.

R4.8 is a seventh deliberate pre-1.0 evidence boundary. Artifact schema v3, Envelope V6, and receipt v6 cannot identify the selected object backend, so the SQLite/PostgreSQL migration again clears request-derived evidence and rollups and switches atomically to Artifact schema v4, `EvidenceEnvelopeV7`, and receipt v7. Provider/model/Source/API-key governance, Manager auth, Request Patch, and other non-request configuration remain. The migration never accesses or deletes Local files or S3 objects.

R7.1 is the destructive legacy-cost boundary. Its SQLite/PostgreSQL migration permanently removes every old pricing, monetary-budget, request-cost, and derived-cost table or column. RequestRecords and their non-cost Usage, Diagnostic Events, and Artifacts remain. Its cost-free transitional receipt was not retained as the current write contract. There is no legacy read model, archive, compatibility route, or automatic migration into the active R7 cost domain.

Every authenticated registered operation now freezes at most one terminal `EvidenceEnvelopeV12`: one immutable RequestRecord, including the optional Logical Model ID/name/revision snapshot; optional UsageFact, billing/rating context, CostFact, reported-cost, and credit-settlement facts when applicable; its complete ordered Diagnostic Event V3 set; and zero to four immutable initial Artifact manifests in `DownstreamRequest → UpstreamRequest → UpstreamResponse → DownstreamResponse` order. Generation, Embedding, Rerank, and CountTokens attempt request capture at the authenticated downstream and final upstream materialization points. Finite responses retain the R4.6 complete-body path. Actual SSE incrementally captures the exact accepted upstream raw SSE records and the exact serialized downstream events produced by the gateway into two independent, single-member gzip objects. Normal protocol completion is `COMPLETE`; an atomic readable prefix can be `PARTIAL` with a typed reason. Models List has no Artifact or fake upstream execution, but its actual finite response mode and status are recorded. Request intent remains separate from `actual_response_mode` and `downstream_http_status`. The independent V11 canonical/hash contract remains fixed for historical verification.

The core Diagnostic Timeline is sparse decision and Transform evidence, not a stage log. Its sealed Diagnostic Event V3 union covers final Source selection, one API Key ACL decision, governance admission/rejection/failure, Provider Key selection, Request Patch evaluation/layers/rules/conflicts, Transform segment summaries/grouped issues, Usage observation degradation, billing decisions, and explicit collection truncation. `sequence` is the only ordering authority. Each request is bounded to 128 events: 4 core decisions, 1 Patch evaluation, 4 Patch layers, 44 Patch-detail events, up to 68 Transform events, up to 6 Usage events, and 1 truncation slot. A request can observe `REQUEST` plus one response segment (`NON_STREAM_RESPONSE` or `STREAM_RESPONSE`); response projection follows the actual response mode, not request intent. Each observed Transform segment retains one typed summary and at most 33 grouped Issues. Events and their sealed typed details are stored relationally in the same transaction as the RequestRecord, Usage/Cost/Credit facts, Artifact metadata, and receipt v12—there is no diagnostic JSON/JSONB container or generic key/value table.

Neither RequestRecord nor Diagnostic Events store request/response bodies, headers, cookies, API keys, Provider credentials, tool/media payloads, Transform safe summaries, Artifact bytes, raw upstream errors, Patch values, complete Patch documents, body diffs, or candidate ID lists. Captured application bytes and readable atomic prefixes live only in the startup-selected Local or S3 object backend; the relational `request_artifact` row stores a closed set of typed capture/lifecycle metadata, logical object identity, sizes, integrity hashes, `LOCAL | S3`, and—only for `PARTIAL`—one of seven typed reasons. It never stores a Local absolute path or physical S3 endpoint, bucket, prefix, credential, upload ID, or joined key. Envelope V12 authenticates only the immutable initial manifests; PRESENT/MISSING/CORRUPT lifecycle state is updated separately. Transform detail remains bounded and payload-free, and ordinary logs never contain Body bytes, request or response Body hashes, Artifact hashes, or object locators. If freeze, admission, retry, or persistence cannot produce a valid terminal envelope, the writer records a typed in-memory gap instead of fabricating an UNKNOWN, PENDING, or Timeline event.

Manager endpoints are `GET /ai/manager/api/request-records`, `GET /ai/manager/api/request-records/{request_id}`, lazy `GET /ai/manager/api/request-records/{request_id}/diagnostics`, lazy `GET /ai/manager/api/request-records/{request_id}/artifacts`, fixed-kind `GET /ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content`, and authenticated `GET /ai/manager/api/request-artifacts/runtime`. Artifact metadata is schema v4 and reports `LOCAL`, `S3`, or null without exposing a locator. Content accepts only `downstream-request`, `upstream-request`, `upstream-response`, or `downstream-response`, exposes no object key or path, and rejects Range and query parameters. Every successful content response sends the stored gzip object with `Content-Encoding: gzip`; browsers and gzip-aware clients expose the original application bytes. Absence of `Accept-Encoding` is accepted, while explicit gzip rejection or identity-only negotiation returns typed 1307/406. A missing response Artifact that contradicts the actual response facts returns typed 1311. Runtime status exposes only backend, lifecycle/admission, 14 low-cardinality error counters, and last error/recovery times. The complete living contract is documented in `docs/openapi/manager-request-record.openapi.yaml`.

`/ai/manager/ui/record` is a five-tab operator workbench: Overview, Timeline, Patch, Transform, and Payload. It remains a right drawer on desktop and a near-full-height bottom drawer on mobile, with deep links and browser Back preserving list filters, cursor position, items, and scroll. Overview stays lightweight. Timeline, Patch, and Transform share one lazy diagnostics request. Payload separately loads only metadata when opened and presents four independent stages in request/response comparison pairs. `COMPLETE` and `PARTIAL` are both readable; the latter is explicitly labelled as a saved atomic prefix with its typed reason. Hash equal/different badges still require two COMPLETE manifests. Identity JSON/text whose database `original_size_bytes` is no larger than 2 MiB can be viewed on explicit action; each stage has its own view/download, error, retry, and cancellation lifecycle. Larger, binary, encoded, or non-UTF-8 content is not rendered inline. Browser HTTP decoding supplies application bytes, and the UI never manually decompresses gzip or uses wire `Content-Length` to decide preview eligibility.

R4.2's single AppState-owned, bounded in-process Evidence Writer remains the only database persistence path. Ordinary terminal paths do not wait for Artifact I/O or database persistence; a bounded supervised finalizer resolves up to four owning capture handles in canonical stage order before it submits one frozen Envelope V12. Accepted envelopes use one canonical digest over the RequestRecord, optional Logical Model snapshot, optional Usage/Billing/Rating/Cost/Credit facts, ordered Event V3 set, and initial Artifact manifests, including `partial_reason` and `storage_backend`; receipt v12 includes both event and Artifact counts. RequestRecord, typed facts and event details, Artifact metadata, and receipt commit atomically with first-writer-wins conflict handling and finite transient retry.

All `evidence_writer` fields and the whole block are optional startup configuration:

```yaml
evidence_writer:
  queue_capacity: 256
  max_admission_waiters: 64
  admission_wait_timeout_ms: 25
  max_buffered_bytes: 268435456 # 256 MiB total canonical Envelope weight
  max_persist_attempts: 3       # includes the first attempt
  retry_initial_backoff_ms: 100
  retry_max_backoff_ms: 1000
```

Values may be customized, but every bound must remain a finite positive value; `0` and `unlimited` are invalid. `max_buffered_bytes` is a total budget across admission waiters, queued, in-flight, and retrying envelopes, not a 256 KiB per-record cap. A legal envelope larger than the configured total budget becomes an explicit gap. Configuration is startup-only and requires a restart.

This is not a durable message queue. While the process remains alive, every frozen submission reaches persisted, exact-idempotent, conflict, or typed-gap completion, and graceful shutdown drains request cleanup, Evidence persistence, post-commit notifications, then the database runtime. Panic, SIGKILL, process abort, power loss, or host/OS failure can still lose an in-memory tail before it is durably committed, and that same dead process cannot record the loss as a gap. Stronger cross-process guarantees require a separately designed durable spool or receipt-before-response contract; increasing these memory limits is not equivalent.

### Payload Artifacts

`request_artifact` is startup-only and YAML-only. Its discriminated `backend` selects exactly one `LOCAL` or `S3` adapter. Local `root: null` resolves to `<CYDER_DATA_DIR>/artifacts`; S3 requires an explicit HTTP or HTTPS endpoint, region, pre-created dedicated bucket, optional dedicated prefix, and credentials from this YAML only. Use HTTP only inside a trusted isolated network; it does not make the Bucket public or disable request signing, integrity checks, or redirect rejection. There is no AWS environment/profile/IMDS default chain. The defaults are a 256-item queue, two blocking workers, a 512 MiB plaintext budget, 120-second completion and shutdown-drain limits, a one-hour orphan grace period, and a five-minute/128-entry reconciliation pass. `max_buffered_plaintext_bytes` must be at least `max(max_body_size, proxy_request.non_stream_response.decoded_body_limit_bytes)`.

Both backends store the same deterministic standard gzip level 6 bytes. S3 uses conditional Put below 8 MiB and sequential conditional multipart at or above 8 MiB; Manager still performs one verified sequential Get and never exposes S3 directly. Startup rejects Versioning, Object Lock, overlapping Lifecycle, unsafe namespace ownership, or missing ordinary/multipart capabilities. Before changing backend or location, stop the single instance and ensure request-derived evidence is empty; the direct cutover never copies or deletes old physical objects. Artifact failure remains proxy fail-open. R4.8 adds no dual write, fallback, presigned URL, cleanup/retention, event index, diff/search/export, replay, or bundle. See [Payload Artifacts](docs/request-payload-artifacts.md) for the full Local/S3 grammar, bucket policy boundary, credential rotation, switch procedure, runtime status, and operator response.

### Proxy Errors and Upstream Provider Errors

Proxy failures use a stable error fact model with 27 enumerated `code` values, 11 execution stages, and four monotonic response-visibility states: `not_visible`, `headers_committed`, `body_started`, and `unknown`. Before response headers are committed, each public downstream protocol renders that fact in its own final envelope. For authenticated registered operations, the terminal code, stage, visibility, safe summary, HTTP status, timeout phase, and retry-after fact are also frozen into RequestRecord.

| Downstream protocol | Envelope | Stable Cyder code | Canonical request ID |
| --- | --- | --- | --- |
| OpenAI | `{ "error": { "message", "type", "param": null, "code" } }` | `error.code` | `X-Request-ID` Header |
| Responses | OpenAI-compatible error envelope | `error.code` | `X-Request-ID` Header |
| Anthropic | `{ "type": "error", "error": { "type", "message", "code" }, "request_id" }` | `error.code` | Body `request_id`, `request-id`, and `X-Request-ID` use the same UUID |
| Gemini | Google RPC-style `{ "error": { "code", "message", "status", "details" } }` | `error.details[0].metadata.cyder_code` | `error.details[0].metadata.request_id` and `X-Request-ID` use the same UUID |

All four forms omit the old top-level `code` and `message`. The Gemini `details` array contains one `google.rpc.ErrorInfo` with domain `cyder.gateway`: its `reason` is the AIP-193-compatible uppercase form (for example, `RATE_LIMIT_ERROR`), while `metadata.cyder_code` preserves the exact lowercase Cyder stable code. Protocol-prefix 404 and 405 responses use `route_not_found_error` and `method_not_allowed_error`; 405 preserves the route's `Allow` Header. Anthropic HTTP 413 responses use the official `request_too_large` error type.

When an upstream Provider explicitly returns a non-2xx HTTP response, Cyder preserves that Provider response for the current downstream caller inside the long-lived top-level `upstream_error` extension. For example, an upstream JSON 429 currently produces:

```json
{
  "error": {
    "message": "Upstream provider rate limited the request.",
    "type": "rate_limit_error",
    "param": null,
    "code": "upstream_rate_limit_error"
  },
  "upstream_error": {
    "status": 429,
    "content_type": "application/json",
    "body": {
      "error": {
        "message": "quota exceeded",
        "type": "provider_quota"
      }
    },
    "truncated": false,
    "captured_bytes": 62,
    "limit_bytes": 65536
  }
}
```

The Provider body has one reversible representation:

- valid complete JSON uses `body`
- other complete UTF-8 uses `body_text`
- non-UTF-8 uses `body_base64` plus `"body_encoding": "base64"`
- an empty body uses an empty `body_text`
- an over-limit body uses `body_text` or `body_base64` for the captured prefix, sets `truncated: true`, and adds `"notice": "Upstream error body was truncated by the gateway."`

`captured_bytes` is the number of exposed prefix bytes; Cyder does not claim to know the Provider's original total body length. Missing or invalid Provider `Content-Type` is represented as `null`. Other upstream headers, request URLs, queries, credentials, and gateway configuration are never attached to this extension.

This is intentional pass-through diagnostics, not a claim that arbitrary Provider error bodies are safe. A gateway cannot reliably infer which Provider-owned fields are sensitive without destroying useful error evidence. Provider owners remain responsible for their error payloads, and downstream callers authorized to make the request receive the captured payload. Cyder wraps it, selects a reversible representation, and applies a configured disclosure limit; it does not silently rewrite or redact an explicit Provider error.

Gateway-owned failures—such as invalid Provider configuration, connect/request failures without an HTTP response, response-read failures, and downstream response construction failures—do not carry `upstream_error`. Their public message remains fixed. RequestRecord stores that same bounded public summary; more detailed operator diagnostics remain only in structured events and must not leak credentials, payloads, or raw Provider bodies.

Every protocol error returns JSON, `X-Request-ID`, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`. OpenAI, Responses, and Anthropic 401 responses also return `WWW-Authenticate: Bearer`; Gemini does not. Anthropic additionally returns `request-id`. `Retry-After` is emitted only from an exact local producer fact: resettable API Key limits use their next UTC bucket, and Provider Circuit uses its supplied remaining cooldown. Concurrency, ACL, half-open probe, and Provider HTTP errors without a local recovery fact omit it. Provider response Headers are not passed through by this contract.

These envelopes apply only before response Headers are committed. R3.7 owns generic post-commit SSE resource termination, while protocol-specific stream completion remains with R3.14–R3.20; Cyder does not replace an in-progress stream with a new HTTP envelope. The terminal RequestRecord still explains whether headers or body bytes became visible. Ollama remains upstream-only, so unknown `/ai/ollama/*` paths use the ordinary application 404 without Proxy Request ID, CORS, security Headers, authentication, or RequestRecords.

Complete non-stream responses accept only absent/`identity` or `gzip` Content-Encoding and are bounded independently on raw and decoded bytes. SSE requests advertise `Accept-Encoding: identity`; an SSE response with any other encoding is rejected before downstream Headers, while malformed UTF-8 or line/event/buffer/frame overflow after commit terminates the Body without writing a second protocol error. Successful responses inherit only a normalized `Content-Type`, never arbitrary Provider response Headers.

Configure the disclosure limit in the generated or base YAML and restart:

```yaml
outbound_http:
  connect_timeout_seconds: 10
  auxiliary_total_timeout_seconds: 60
proxy_request:
  timeouts:
    request_send_seconds: 7200
    first_byte_seconds: 7200
    response_idle_seconds: 7200
    total_seconds: 7200
  upstream_error_body_limit_bytes: 65536
  non_stream_response:
    raw_body_limit_bytes: 33554432
    decoded_body_limit_bytes: 67108864
  sse_response:
    line_limit_bytes: 4194304
    event_limit_bytes: 8388608
    buffer_limit_bytes: 16777216
    frame_count_limit: 1000000
    upstream_body_limit_bytes: 67108864
    downstream_body_limit_bytes: 67108864
```

Proxy timeout settings are finite and startup-only. The defaults are 2 hours for request send, first response Body, active response idle, and the request total; the accepted phase range is 60 through 86400 seconds and the total range is 300 through 86400 seconds. Auxiliary HTTP operations use a separate 60-second total, with an accepted range of 10 through 300 seconds. `outbound_http.connect_timeout_seconds` accepts 1 through 120 seconds and must not exceed the auxiliary total. The retired `proxy_request.connect_timeout_seconds`, `first_byte_timeout_seconds`, and `total_timeout_seconds` paths fail startup with their replacement paths; timeout values cannot be disabled by null, zero, or omission.

The Provider error disclosure default is 65536 bytes and its accepted startup range is 1024 through 1048576. Complete non-stream responses default to 33554432 raw bytes and 67108864 decoded bytes; each accepts 1048576 through 536870912 bytes. The disclosure limit must not exceed the decoded-body limit. SSE defaults are 4194304 bytes per line, 8388608 bytes per event, 16777216 retained parser bytes, 1000000 blank-line frames, and independent 67108864-byte upstream/downstream application-body limits per request. Parser byte limits accept 1024 through 536870912, body limits accept 1048576 through 536870912, the frame limit accepts 1 through 10000000, and startup enforces `line <= event <= buffer` plus `event <= upstream_body_limit`. These are per-request limits, not a system-wide byte quota.

All of these settings are startup-only. Invalid recognized values fail startup, and there is no environment-variable override or runtime write API for them. Change the base YAML and restart the server.

The only environment variables that can override final config fields are:

- `CYDER_HOST`
- `CYDER_PORT`
- `CYDER_BASE_PATH`
- `CYDER_LOG_LEVEL`
- `CYDER_TIMEZONE`
- `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`

Startup path environment variables are separate:

- `CYDER_DATA_DIR`: data directory root. Docker images set this to `/data/cyder`.
- `CYDER_CONFIG_PATH`: optional explicit external base config file. It changes only the selected YAML path; SQLite and Artifact data still belong to the data directory.

Database URLs, secrets, Redis/cache, runtime state, proxy settings, and governance settings are configured through YAML, not environment variables. `CYDER_LOG_THIRD_PARTY_DEBUG` remains a logging diagnostic switch and is not part of `FinalConfig`.

Before 1.0, Cyder supports exactly one running server instance and does not consider multi-instance compatibility. Redis remains optional and can preserve short-lived runtime state across process restarts, but it does not enable a supported multi-instance deployment. Do not add shared Manager sessions, distributed locks, cross-node singleflight, Pub/Sub invalidation, sticky-session requirements, or other multi-instance scaffolding.

### Manager Browser Authentication

Manager authentication uses three purpose-isolated JWT domains:

- a 10-minute Access JWT, held only in the current page's JavaScript memory and sent as a Bearer credential to ordinary Manager APIs
- a single-use Refresh JWT Family held only inside the server, with a 30-day absolute lifetime and a 7-day idle lifetime
- a Mediator Session JWT sent only as an `HttpOnly`, `SameSite=Strict` Cookie on `<base_path>/manager/api/auth`

The browser never receives the Refresh JWT. Login, bootstrap, password rotation, and `POST <base_path>/manager/api/auth/access` return JSON containing only `access_token`. Access is never written to `localStorage`, `sessionStorage`, IndexedDB, a Cookie, or a URL. On first load, the frontend removes only the legacy `auth_token` key from local and session storage, then asks `/auth/access` whether the HttpOnly session is usable.

Set an independent, random root secret of at least 32 bytes and, outside loopback development, configure the exact HTTPS origin that serves both the Manager UI and API:

```yaml
jwt_secret: "<independent random value of at least 32 bytes>"
manager_auth:
  browser_origin: "https://cyder-admin.example.com"
```

`CYDER_MANAGER_AUTH_BROWSER_ORIGIN` is the only environment override for this field. The value must be one exact `http(s)://host[:port]` origin with no path, query, fragment, userinfo, wildcard, or list. A non-loopback origin must use HTTPS. If the field is omitted, browser Auth commands are accepted only when both the TCP peer and request Origin are loopback.

Production uses `__Secure-cyder_manager_session` with `Secure`; explicit loopback development uses `cyder_manager_session_dev` without the `__Secure-` prefix. Both are `HttpOnly`, `SameSite=Strict`, omit `Domain`, and use `Path=<base_path>/manager/api/auth`. A reverse proxy must preserve the browser's real `Origin`, terminate TLS for production, and must not rely on `Host`, `Forwarded`, or `X-Forwarded-Proto` to infer the Manager origin.

Changing `jwt_secret` is an intentional hard cutover: all Manager sessions become invalid and every browser must log in again. There is no previous-secret overlap or gradual JWT rotation. This does not invalidate downstream Proxy API keys, whose authentication is independent.

The R2.11 pre-1.0 migration clears historical Manager session rows while preserving the Manager password verifier. After upgrading, remove any stale `auth_token` storage through the current UI load and log in again. Do not attempt to preserve or import old Access/Refresh Token Pair data.

### Secret Encryption and Provider Credentials

Every installation must configure one current 32-byte master key, regardless of downstream mode. Generate an independent random value (for example, `openssl rand -hex 32`) and place it in the base YAML before startup:

```yaml
secret_encryption:
  downstream_mode: one_time
  encryption_key: "<exactly 64 hexadecimal characters>"
  previous_encryption_key: null
```

`encryption_key` must contain exactly 64 hexadecimal characters without an encoding prefix. It is required even in the default `one_time` mode because Provider credentials are always stored as XChaCha20-Poly1305 ciphertext. The keys are read only from normal YAML configuration; there is no environment-variable, generated fallback, key-file, or KMS source.

Downstream API keys always authenticate through a stored SHA-256 hash. `one_time` makes Create and Rotate return plaintext once and stores no recoverable copy. Save that response immediately; if it is lost, rotate the downstream API key again. `recoverable` additionally stores downstream ciphertext and enables an explicit manager Reveal action.

Provider credentials use the same master key with a separate authenticated-encryption domain. Manager list/detail responses, runtime caches, and normal logs contain only identifiers, masks, or ciphertext—not usable plaintext. Create and Replace accept a new secret, Reveal is an explicit POST action, and disabled or deleted Provider keys are not selected. Vertex and Vertex OpenAI credentials must be complete Google service-account JSON; the service account is decrypted only long enough to obtain an OAuth token.

To replace a configured master key, set the new value as `encryption_key` and the existing value as `previous_encryption_key`, then restart. Before Axum begins serving requests, Cyder processes downstream and Provider ciphertext in one database transaction. Matching Previous ciphertext is re-encrypted with Current; every non-deleted Provider credential must also authenticate, decrypt, and match its keyed fingerprint. Remove `previous_encryption_key` only after a successful startup. Unknown or damaged downstream ciphertext is preserved and becomes unavailable to Reveal, but an unknown, incomplete, damaged, or mismatched Provider credential rolls back the whole rotation and prevents startup.

Losing the master key does not invalidate downstream callers because their authentication remains hash-based, but it does make encrypted downstream plaintext unavailable and prevents Provider credentials from being used. Restore the correct key configuration; after startup, rotate affected downstream keys and Replace affected Provider credentials as necessary.

### R2.7 Development Upgrade Boundary

R2.7 is intentionally destructive for pre-1.0 Provider credentials. Its paired SQLite/PostgreSQL migration deletes every historical `provider_api_key` row, clears `request_log.provider_api_key_id`, and preserves providers, models, and request logs. Before upgrading:

1. Back up the database if you need a rollback snapshot.
2. Configure the required current `secret_encryption.encryption_key`.
3. Apply/start the upgraded application.
4. Re-enter each Provider credential in the Provider management page and verify connectivity.

Historical Provider secrets are not migrated or recoverable after this migration. The final pre-1.0-to-1.0 upgrade will require a clean database as described in the roadmap. The previous Portable Config import/export implementation has also been removed; no current endpoint, UI, file format, or compatibility path can be used to preserve or transfer these credentials. Portable Config will be redesigned from a new 1.0 domain contract in R7.9.

### R3.20 Ollama boundary and upgrade warning

R3.20 removes the unfinished native Ollama wire family. The current gateway
has four upstream wire families and four downstream protocol families. An
Ollama deployment can still be used through a regular `OPENAI_COMPATIBLE`
Source pointed at its OpenAI-compatible `/v1` root; this is a deployment recipe,
not a special Ollama Profile or transport.

The R3.20 migration is destructive and has no down migration. Back up the
database before upgrading. It clears all Request Logs and their then-current derived
metric tables, and deletes Ollama Sources (including soft-deleted rows) plus
their Source-bound model bindings and Request Patch variants/rules. It retains
Providers, Provider Keys, Models, non-Ollama Sources, downstream API Keys and
their governance rollups, and Manager data. It does not
convert base URLs, defaults, bindings, or patches; rebuild those explicitly
after the upgrade. The full procedure and manual Chat/Embeddings smoke steps
are in [Ollama through OpenAI-Compatible](docs/ollama-openai-compatible.md).

## Common Commands

Human local shortcuts are available through `just` from the repository root:

| Command | Purpose |
| --- | --- |
| `just --list` | Show available shortcuts |
| `just dev` | Run backend and frontend dev servers together |
| `just dev-backend` | Run backend dev server |
| `just dev-front` | Ensure frontend deps and run Vite dev server |
| `just install-front-deps` | Ensure frontend dependencies for development |
| `just front-ci-deps` | Install locked frontend dependencies |
| `just build` | Build backend and frontend |
| `just build-backend` | Build backend |
| `just build-front` | Build frontend |
| `just test` | Run backend and frontend tests |
| `just test-backend` | Run backend tests |
| `just test-front` | Run frontend tests |
| `just check` | Run local aggregate checks |
| `just fmt` | Format Rust sources |
| `just fmt-check` | Check Rust formatting |
| `just log-lint` | Run backend log lint |
| `just i18n-check` | Check frontend i18n coverage |
| `just transform-gate` | Run transform quality gate |
| `just transform-gate-report` | Run transform quality gate and write a JSON report |

The transform targets now belong to `cyder-transform`. Their native commands are
`cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick`
and `cargo bench --locked -p cyder-transform --bench transform_benchmark`.

## Main Routes

Assuming `base_path: /ai`:

### Management Console

- UI: `/ai/manager/ui`
- API: `/ai/manager/api/*`

### Gateway Endpoints

- OpenAI-compatible: `/ai/openai/*` and `/ai/openai/v1/*`
- Responses-compatible: `/ai/responses/*` and `/ai/responses/v1/*`
- Anthropic-compatible: `/ai/anthropic/*` and `/ai/anthropic/v1/*`
- Gemini-compatible: `/ai/gemini/*`, `/ai/gemini/v1/*`, and `/ai/gemini/v1beta/*`

The independent read-only account endpoint is `GET /ai/account/balance`. It is
not nested under a protocol family and accepts only the caller's issued Bearer
API key. See [Provider and API Key balance queries](docs/provider-balance.md).

The unversioned routes are direct compatibility aliases for the current `/v1`
semantics, not redirects or a permanent protocol-version claim. There is no
public `/ai/ollama/*` route and no native `/api/chat`, `/api/embed`,
`/api/generate`, or `/api/tags` gateway contract. See [Ollama through
OpenAI-Compatible](docs/ollama-openai-compatible.md) for the supported
`OPENAI_COMPATIBLE` recipe and the generated [Protocol Compatibility
Matrix](docs/protocol-compatibility.md) for exact routes, profiles, current
generation cells, utility boundaries, and evidence.

### System Endpoints

- `GET /ai/health` is dependency-free liveness and always returns HTTP 200 with
  `{"status":"ok"}` while the process can serve the handler.
- `GET /ai/ready` returns HTTP 200 with `{"status":"ok"}` only when the
  Database immediate readiness probe succeeds and the Evidence Writer lifecycle
  is `OPEN`; otherwise it returns HTTP 503 with `{"status":"error"}`.

Both responses intentionally expose only `status`, never component topology or
errors. Redis is not a hard readiness dependency when its configured
Memory/Database fallback keeps the gateway safe; Artifact, Prometheus, Metrics
reconciliation, Provider checks, and Manager queries are also excluded. Use
structured events and the optional [current-process Prometheus endpoint](docs/prometheus-metrics.md)
for component detail.

## Web Security and Reverse Proxies

The Manager UI/API is same-origin and does not expose CORS. Its responses carry a strict script CSP, anti-embedding and content-type protections, a minimal permissions policy, and status-aware cache rules.

The four public AI protocol prefixes allow browser calls from any Origin with GET/POST, mirrored request headers, exposed response headers, no credentials, and a 600-second preflight cache. Manager, System, and base fallback routes do not inherit this public CORS policy.

Client IP defaults to the TCP peer. To trust a reverse proxy, add only its canonical CIDR to `client_identity.trusted_proxy_cidrs`; the proxy must clear untrusted forwarding headers before generating `Forwarded` or `X-Forwarded-For`. Invalid metadata from a trusted peer is rejected rather than silently falling back.

`client_identity` is YAML-only startup configuration. `max_forwarded_hops` defaults to 8 and accepts 1 through 32; restart the server after changing either field.

See [Web Security and Client Identity](docs/web-security-client-identity.md) for the exact headers, cache/CORS matrix, configuration validation, resolution algorithm, Nginx/Caddy patterns, privacy rules, and troubleshooting steps.

## Testing Notes

Primary backend verification:

- `cargo fmt --all -- --check`
- `cargo check --locked --workspace --all-targets`
- `cargo test --locked --workspace`
- `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick`

The human `just check` shortcut includes the full backend workspace test suite
plus the frontend checks. Agent-driven work uses the native commands above.

Frontend verification:

- `just i18n-check`
- `just test-front`
- `just build-front`

Current test coverage is strong across transform, proxy, cost, governance, and runtime logic.

## Current Priorities

Based on the current codebase, the most valuable next steps are:

1. stabilize and verify the direct `provider/model` execution path
2. tighten manager authentication and secret ownership
3. productize transform diagnostics without recreating the retired request-bundle contract
4. finish the remaining `api_key` naming, documentation, and test convergence
5. redesign retry/fallback, replay, and proactive alerts as separate domains before implementation

## Docker

Build the Linux amd64 image from the repository root. It contains SQLite,
PostgreSQL, Local, and S3 support in one product binary:

```bash
docker build --platform linux/amd64 -t cyder-api:dev .
```

The maintained deployment entry point is [Single-instance Docker deployment](docs/deployment.md).
It covers the minimal and full Compose layouts, `.env`/YAML ownership, fixed
non-root defaults and custom UID handling, internal MinIO initialization,
Manager bootstrap, shutdown budgets, direct Docker run, diagnostics, Portable
V2 cutover, rollback, and backup responsibility.

The image defaults to numeric uid/gid `1000:1000` and never starts as root to
repair a mount. It has no named application user, performs no recursive
`chown`, and creates runtime subdirectories with a restrictive umask. Prepare
every bind mount for the selected runtime uid/gid before startup.

The tracked reference remains available without network or mutable setup:

```bash
docker run --rm --network none cyder-api:dev config example
```

The unconfigured first start fails closed and never bootstraps or modifies a
config file. Container `config example`, `check config`, and help skip mutable
data-directory preparation; `check config` remains read-only and performs no
network operations even without `--network none`.

On the measured Linux build host, a genuine zero-cache Buildx build succeeded
with a 10.49 GiB peak and produced a 102,975,606-byte `linux/amd64` image. Plan
at least 13 GiB for one equivalent cold build. The application compiler reached
85,588 VMAs: the host default `vm.max_map_count=65530` caused an LLVM allocation
abort even though memory remained available and no cgroup OOM occurred, while a
temporary value of `1048576` allowed the build to complete. This is a build-host
constraint, not a runtime-container requirement. Because the setting is global,
evaluate other workloads and prefer a temporary, automatically reverted change
or a dedicated builder over changing a shared host persistently.

The runtime image keeps application artifacts under `/opt/cyder`:

- binary: `/opt/cyder/bin/cyder-api`
- management UI assets: `/opt/cyder/public`
- read-only configuration reference: `/opt/cyder/config.example.yaml`

Mutable local state is under `/data/cyder`:

- explicitly managed base configuration: `/data/cyder/config/config.yaml`
- SQLite database files: `/data/cyder/db`
- managed request Artifact objects: `/data/cyder/artifacts`

The image sets `CYDER_DATA_DIR=/data/cyder` but declares no implicit volume;
official deployment assets use an explicit bind mount. Temporary process files
use `/tmp/cyder-api` and are not persisted. PostgreSQL and Redis settings remain
YAML inputs, not new environment configuration fields.

## Release Workflow

Release publishing is tag-driven. Push a semver tag that matches `server/Cargo.toml`, for example `v0.7.0`, and the `Release` workflow will:

1. verify the tag is on `master` and that CI passed for the tagged commit
2. run the transform quality gate
3. build and push GHCR/Docker Hub `X.Y.Z` images
4. create or update a draft GitHub Release with a release manifest and checksum
5. after the `release` environment gate, promote `X.Y` and `latest` image tags and publish the GitHub Release

Do not publish releases directly from the GitHub Release UI. Use the same tag with `workflow_dispatch` only to recover a failed release run. Recovery reruns reuse existing `X.Y.Z` images only when both registries already contain them; if only one registry has the version image, the workflow fails instead of overwriting an immutable tag.

## Summary

Cyder API is already beyond the "CRUD plus proxy" stage. It has the core shape of a single-admin LLM gateway with strong transformation logic and an operations console. The next stage is to make that core smaller, safer, and easier to reason about before selectively rebuilding advanced resilience and debugging capabilities.
