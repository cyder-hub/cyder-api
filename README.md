# Cyder API

Cyder API is a single-admin LLM gateway built with Rust and Vue. It sits between downstream callers and upstream model providers, handling protocol translation, User and API Key governance, runtime operations, and RequestRecord evidence.

The project is already suitable for:

- self-hosted usage by one administrator
- fixed admin/manager/user browser identities; seven personal pages plus Profile, own Keys, password and TOTP maintenance/recovery
- delegated manager operation of Providers, Models, Request Patch, pricing and Groups, with account and financial governance reserved to the unique admin
- issuing multiple downstream API Keys under Users with shared governance limits
- proxying multiple upstream providers behind a unified gateway
- operating the system through a management console

It is not yet a fully mature high-availability gateway. Before 1.0, the focus is a small, stable direct-routing core, manager-auth hardening, transform quality, and removal of legacy contracts. Retry/fallback, replay, and proactive alerting require new designs and are intentionally absent from the current baseline.

## Current Product Position

This repository should be understood as:

- a single-admin LLM gateway
- not a multi-tenant SaaS platform
- not a tenant or end-user billing portal
- not an RBAC/team/workspace product

If you are making roadmap decisions, prioritize:

- gateway stability
- routing and upstream resilience
- observability and debugging
- User and API Key governance
- usage visibility, rate-card governance, cost analysis, and credit operations

Do not prioritize multi-tenant account systems unless explicitly required.

## What Already Exists

Current code already provides:

- four public downstream protocol families: OpenAI, Responses, Anthropic, and Gemini
- four upstream wire families: OpenAI, Responses, Anthropic, and Gemini
- sixteen Provider Channel types, including CLIProxyAPI, SiliconFlow, OpenRouter, OpenCode Zen, xAI, and New API
- Ollama deployments connect through an ordinary `OPENAI_COMPATIBLE` Provider Channel whose API root points at Ollama's OpenAI-compatible `/v1`; native Ollama endpoints are not a Cyder gateway contract
- deep request/response transformation, including streaming, tool calls, reasoning, and multimodal content
- provider, model, downstream User, and subordinate API Key management
- single-target Logical Model management with renameable base names, dynamically inherited suffix families, strict public-name uniqueness, group-based Logical and physical authorization, four-protocol directory/execution, and one frozen physical target per request
- User governance: shared RPM, concurrency, wallet and replenishment; Key expiry and credential state
- admin/manager-managed User Groups and an optional default group for new Users; an admin-governed global per-User Key limit (default 5)
- immutable native Evidence V23 with retained V22 reads for supported billable operations, binding the actual User and subordinate Key/Credential
- Pricing V5 with fixed units and USD/CNY, shared exact FX history, immutable saved usage/pricing/money facts, cost analysis and User-wallet governance
- provider runtime aggregation and operational status views
- optional current-process Prometheus/OpenMetrics export at fixed root `/metrics`
- minimal `/api/health` liveness and Database/Evidence-aware `/api/ready` readiness
- an explicit unsupported tracing boundary that strips `traceparent`, `tracestate`, and `baggage` before upstream dispatch
- request patch rules with inheritance, conflict detection, and runtime trace
- request-level log persistence with status, timing, and token summaries
- dashboard, provider runtime, Record, Usage Statistics, User Group and admin-only User management pages; every identity has personal Home, Records, Statistics, Credit, Models, Keys, Sensitive content and Profile
- User-bound whole-request statistics, exact wallet transactions, safe failure guidance, and call-name-specific cURL/Python/TypeScript examples; see [User console](docs/user-console.md) and [connection examples](docs/connection-examples.md)
- manual, session-only Provider balance queries plus a read-only Key-authenticated User wallet endpoint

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
3. the five allowlisted configuration environment variables listed below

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

- server bind settings: `host`, `port`; routes are fixed at `/app`, `/api`, and `/ai`
- manager auth: initialize the password in Web Bootstrap; configure a 32-byte-or-longer `jwt_secret` and an exact `manager_auth.browser_origin` for non-loopback browser access
- wallet: `wallet.default_currency` is USD unless YAML explicitly selects CNY; it affects only new wallets and has no environment override
- trusted reverse proxies: `client_identity` (empty trust list by default)
- database: `db_url`
- downstream secret handling: `secret_encryption`
- proxy request behavior: `proxy_request`
- bounded RequestRecord persistence: `evidence_writer`
- bounded Local request and finite-response Body capture: `request_artifact`
- provider governance: `provider_governance`
- cache: `cache`, optional `redis`

Current built-in database backends are SQLite and PostgreSQL; other database URL schemes are not supported.

`base_path` and `CYDER_BASE_PATH` are retired inputs and fail validation. The
browser UI uses `/app`, account and management APIs use `/api`, and downstream
proxy operations use `/ai`.

### Balance Queries

The management console can store an optional five-field balance-query
configuration on the current Provider root and manually query every eligible
Provider credential in one bounded batch. This configuration is current state,
not ProviderVersion history; results remain only in the current browser
session and are never persisted. Downstream callers can independently read
their owning User's settled wallet balance at `GET
/ai/account/balance` with their issued Bearer API key. That read does
not consume generation governance or create request, usage, cost, credit, or
Evidence facts.

See [Provider and User wallet balance queries](docs/provider-balance.md) for the
five fields, restricted Decimal expression language, DeepSeek/OpenRouter/Cyder
examples, concurrency and timeout semantics, exact-money rules, errors,
Portable behavior, and migration rollback boundary.

### Logical Models

Logical Models provide stable downstream names for one physical target. Names
containing `/` remain direct `provider/model` requests; names without `/`
resolve only through the Logical public-name registry and never fall back to a
physical Model. Each Logical Model has a monotonic revision, an enabled flag,
and one capability policy:

- `FOLLOW_TARGET` exposes the target's current capabilities.
- `ALLOW_ONLY` exposes the intersection with an explicit list; the list may be
  empty and cannot add a capability the target lacks.

The capability catalog distinguishes conversation, standalone image generation,
image edit, embedding, rerank, count tokens, conversation image output, and the
hosted image tool. It derives the six business operations from those
capabilities. A Channel API declares an operation set, and directory,
Availability, and execution all evaluate the same set. Local `/models`
directory responses are authenticated and governed but are not a billable
business operation and do not create Evidence.

Direct physical access is controlled by `is_direct_access_enabled`. Logical
execution deliberately ignores that flag after resolving its target, then
requires User Group authorization for both the Logical name and physical
Provider/Model target. Any DENY in an active group wins within either layer. When a
conversation uses a hosted image tool, the tool must be another physical Model
under the same Provider and passes its own physical group check. The Provider's
optional default image tool and an explicit request tool follow the same rule.

A resolved request freezes the full public name, Logical identity, physical
Provider and Model, selected Channel API, request contract, capability plan,
credential identity, and evaluated Request Patch plan before dispatch. The
runtime dispatches at most once. Responses keep the requested public identity,
while immutable Evidence V23 records the owning User and the actual primary and optional tool
components that executed.

Availability Explain reads the same Catalog and trusted User Group snapshot as
execution. It does not select or decrypt a Provider credential,
consume governance capacity, probe runtime health, send a network request, or
persist a trace. Stale or inconsistent snapshots fail closed.

The Manager UI route is `/app/admin/logical-model`. Current Manager
contracts provide create, list, get, revision-checked update and delete,
public-name registry inspection, and per-Logical availability:
[`docs/openapi/manager-logical-model.openapi.yaml`](docs/openapi/manager-logical-model.openapi.yaml).
Provider capability, default hosted-image-tool, Channel, Model, billing-scene,
and Request Patch management are documented in
[`docs/openapi/manager-provider.openapi.yaml`](docs/openapi/manager-provider.openapi.yaml).
Retry/fallback and multi-target routing are outside this contract.

### Proxy Request Identity

Every request handled by the public Proxy surface—under `/ai/openai/*`, `/ai/anthropic/*`, `/ai/gemini/*`, or the aggregate `/ai/*` entry—receives a gateway-owned canonical request identity:

- Cyder always generates `X-Request-ID` as a lowercase, hyphenated UUID v4 at the outer proxy boundary.
- A caller-provided `X-Request-ID` is ignored. It cannot become the canonical identity or override the response, upstream request, structured events, or RequestRecord.
- A caller may instead send one `X-Client-Request-ID`. It is accepted only when it is 1–64 ASCII characters from `[A-Za-z0-9._:-]`. Empty, unsafe, overlong, non-UTF-8, or repeated values are ignored without logging the rejected value.
- A valid client ID is echoed in `X-Client-Request-ID` and stored as an optional, non-unique troubleshooting field. It is caller-provided and must never be treated as identity, authentication, authorization, or trusted evidence.

The canonical ID is returned on success, authentication and client-identity errors, Proxy 404/405 responses, and CORS preflight responses. It is sent to the selected upstream as `X-Request-ID`, included in structured events, and becomes the public key of a RequestRecord only after downstream API-key authentication succeeds for a registered business operation. Local model directories and authentication, route/extractor, and client-identity failures do not create RequestRecords. `X-Client-Request-ID` is never sent upstream. Manager, System, account balance, and paths outside the configured base path stay outside this identity layer.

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
Key, Logical Model, Provider, physical Model, Channel type/API, and Provider API
Key IDs as those facts form. `proxy.request_completed` is the only terminal log
event; `proxy.http_response_ready` is non-terminal for streaming responses.
Missing identities are omitted, never filled with placeholders. The exact 11
strict event schemas, terminal levels, data-minimization rules, Manager event
semantics, and troubleshooting workflow are documented in the
[Observability Contract](docs/observability.md).

### Management operation results and external monitoring

Selected management actions have append-only [operation result records](docs/operation-audit.md). One independent best-effort insert captures the actual result and typed changes. Logging failure cannot roll back business work or block authorized Secret/Artifact release. Current permissions constrain queries and exact historical associations. Personal self-service, diagnostics and ordinary reads do not create these records.

[Operations notifications are retired](docs/operations-notifications.md), including settings, Secrets, events, queues, APIs, pages and both owners. The fixed catalog has ten tasks. A standalone internal TLS SMTP transport retains local tests and has no current business consumer. External [Grafana/Prometheus examples](deploy/observability/README.md) remain available without deploying monitoring or adding probes.

Million-scale tests and the prior capacity matrix are **SKIPPED_NOT_REQUIRED**. Required ignored PostgreSQL/Redis cases are explicitly discovered and executed; ignored cases alone are not passes. Focused correctness, integration and bounded-resource checks remain; older capacity results are retained as historical evidence.

### RequestRecord evidence and operations

The current paired SQLite/PostgreSQL chain has **30 steps,43 business tables
and 389 columns, with a maximum of30 columns per table**. Frozen steps 27/28/29
retain their original 85/766,73/667 and 55/489 boundaries and resets. Step 30
preserves Source 29 requests, JSON bytes, wallet facts, enabled plans, sessions,
Secrets and bodies. It removes the approved diagnostic/audit/notification
state and requires explicit diagnostic consumer-Key reselection. Current 30
startup validates without repeating cleanup. Earlier prefixes still cross the
frozen step 28/29 resets.

Read [phase-three upgrade and recovery](docs/database-refactor-phase3-upgrade.md)
before replacing a program: stop/join the old process and preserve a matched
old program/UI/config/Secret, DB and Local/S3 object set. Interrupted sends may
already be accepted remotely; the new program does not resume old notification
work. PostgreSQL exact catalog recovery uses verified physical backup/WAL;
`pg_dump` is not equivalent. The old program rejects30; restoring its old set
discards post-switch facts and can revive old notification behavior. Historical
[phase one](docs/database-refactor-phase1-upgrade.md),
[phase two](docs/database-refactor-phase2-upgrade.md) and
[R10.2 cutover](docs/r10.2-operator-cutover.md) keep their historical meaning.
Statistics read saved22/23 facts directly, with no result cache, rebuild worker
or later USD backfill. See [performance logs](docs/performance-logs.md) and
[usage accounting](docs/home-usage-accounting.md).

The R10.6/R10.8 increment adds CLIProxyAPI, SiliconFlow, and Rules V4, and the
R10.4/R10.7 increment adds OpenRouter and OpenCode Zen under Rules V5 while
preserving the complete current database graph; neither increment requires an
empty replacement database. See [CLIProxyAPI and
SiliconFlow](docs/cliproxyapi-siliconflow.md) and [OpenRouter and OpenCode
Zen](docs/openrouter-opencode-zen.md).

The historical R10.5/R10.9 increment added xAI and New API under Rules V6 while retaining
existing business data and immutable historical context; see [xAI and New
API](docs/xai-newapi.md).

Historical step 17 migrated retained Keys to User ownership and one wallet
per User; current User RPM/concurrency replaced Key quotas. An old 16-step
binary rejects that upgraded database. Steps 18 and 19 added browser login,
then the personal console, User Groups and Key-count policy. See
[User foundation](docs/user-foundation.md) and [User console](docs/user-console.md)
for the current contract and backup/restore procedure.

Step 20 adds [sensitive-content protection](docs/sensitive-content.md), disabled
by default, without rewriting prior migrations or historical evidence. Each User
can block or replace supported conversation fields across all their Keys, preview
the whole draft, and inspect safe immutable request summaries. Saved policies are
encrypted; existing four-stage Artifact content remains actual application bytes.

The six registered business operations are `CONVERSATION`,
`IMAGE_GENERATION`, `IMAGE_EDIT`, `EMBEDDING`, `RERANK`, and `COUNT_TOKENS`.
Channel API definitions publish the complete operation set they implement.
Local model-directory routes remain outside this billable Evidence boundary.

Every authenticated registered operation freezes at most one terminal
**Evidence V23**. Its core tables are `request_record`(30 columns),
`request_record_data`(30),`request_record_tool`(12) and `request_artifact`(14).
The request root binds the actual User, subordinate Key/Credential and retained
model/Provider versions. Ordinary data columns hold timing, usage and valuation,
cost and wallet summaries; `detail_json` and `billing_json` retain the saved
explanation. A hosted tool owns a share, not an extra primary request or TPS.
Reliable request/response transform states and optional safe grouped events are independent of transport outcome. Retained V22 JSON remains byte-identical and is not upgraded into invented conversion facts. Four-stage Artifact capture keeps its existing contract.

Transform-owned observations pass through the native normalizer and frozen
Pricing V5 calculator. The finalizer resolves owned captures in canonical
`DownstreamRequest -> UpstreamRequest -> UpstreamResponse -> DownstreamResponse`
order. One bounded Writer atomically commits the native graph, applicable
adjuncts and at most one actual `COST_DEBIT`, with first-writer-wins idempotency.
Unknown usage/specification/price remains explicit. Known posted zero and
incomplete settlement are separate facts; no automatic later rerating/debit runs.

V5 prices use fixed million-Token and one-Image/Request units and USD/CNY.
Every dispatch freezes one committed effective USD/CNY fact; no effective fact
blocks model dispatch in all four accounting modes, while login and basic
health/readiness remain available. Initialize FX through management. List and
ordinary statistics reads use indexed summaries; detailed usage JSON is read
only when requested. Personal pages expose only the current User's permitted
wallet and usage explanation.

RequestRecord and Diagnostic facts never store request or response bodies,
headers, cookies, API keys, Provider credentials, tool/media payloads, raw
upstream errors, Patch values, complete Patch documents, or body diffs.
Captured application bytes and readable atomic prefixes live only in the
startup-selected Local or S3 object backend. Relational Artifact rows store
typed capture/lifecycle metadata, sizes, integrity hashes, and the storage
backend without exposing local paths, S3 endpoints, buckets, credentials,
upload IDs, or object keys.

Manager request endpoints are `GET /api/admin/request-records`,
`GET /api/admin/request-records/{request_id}`, lazy diagnostics and
Artifact metadata endpoints below that request, fixed-kind Artifact content,
and `GET /api/admin/request-artifacts/runtime`. The complete DTO and error
contract is in
[`docs/openapi/manager-request-record.openapi.yaml`](docs/openapi/manager-request-record.openapi.yaml).
The management Record page presents the same current graph and loads payload
content only on explicit operator action.

The Evidence Writer is an in-process bounded persistence path. Configuration
controls finite queue, waiter, byte, retry, and backoff limits; shutdown drains
the request owners, Artifact work, finalizers, and writer in order within the
global deadline. See
[`docs/backend-architecture.md`](docs/backend-architecture.md) and
[`docs/request-payload-artifacts.md`](docs/request-payload-artifacts.md) for
the ownership and failure contracts.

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

Every protocol error returns JSON, `X-Request-ID`, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`. OpenAI, Responses, and Anthropic 401 responses also return `WWW-Authenticate: Bearer`; Gemini does not. Anthropic additionally returns `request-id`. `Retry-After` is emitted only from an exact local producer fact: resettable User RPM uses its next UTC bucket, and Provider Circuit uses its supplied remaining cooldown. Concurrency, ACL, half-open probe, and Provider HTTP errors without a local recovery fact omit it. Provider response Headers are not passed through by this contract.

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
- `CYDER_LOG_LEVEL`
- `CYDER_TIMEZONE`
- `CYDER_MANAGER_AUTH_BROWSER_ORIGIN`

Startup path environment variables are separate:

- `CYDER_DATA_DIR`: data directory root. Docker images set this to `/data/cyder`.
- `CYDER_CONFIG_PATH`: optional explicit external base config file. It changes only the selected YAML path; SQLite and Artifact data still belong to the data directory.

Database URLs, secrets, Redis/cache, runtime state, proxy settings, and governance settings are configured through YAML, not environment variables. `CYDER_LOG_THIRD_PARTY_DEBUG` remains a logging diagnostic switch and is not part of `FinalConfig`.
Any present `CYDER_BASE_PATH`, even an empty value, is a retired-input error.

Before 1.0, Cyder supports exactly one running server instance and does not consider multi-instance compatibility. Redis remains optional and can preserve short-lived runtime state across process restarts, but it does not enable a supported multi-instance deployment. Do not add shared Manager sessions, distributed locks, cross-node singleflight, Pub/Sub invalidation, sticky-session requirements, or other multi-instance scaffolding.

### Browser Authentication

User authentication uses three purpose-isolated JWT domains:

- a 10-minute Access JWT, held only in the current page's JavaScript memory and sent as a Bearer credential to `/api/me` or, for admin/manager, the permitted `/api/admin/*` operations
- a single-use Refresh JWT Family held only inside the server, with a 30-day absolute lifetime and a 7-day idle lifetime
- a Mediator Session JWT sent only as an `HttpOnly`, `SameSite=Strict` Cookie on `/api/auth`

The browser never receives the Refresh JWT. Login, bootstrap, password change, and `POST /api/auth/access` return JSON containing the current subject and `access_token`. Access is never written to `localStorage`, `sessionStorage`, IndexedDB, a Cookie, or a URL.

Set an independent, random root secret of at least 32 bytes and, outside loopback development, configure the exact HTTPS origin that serves both the Manager UI and API:

```yaml
jwt_secret: "<independent random value of at least 32 bytes>"
manager_auth:
  browser_origin: "https://cyder-admin.example.com"
```

`CYDER_MANAGER_AUTH_BROWSER_ORIGIN` is the only environment override for this field. The value must be one exact `http(s)://host[:port]` origin with no path, query, fragment, userinfo, wildcard, or list. A non-loopback origin must use HTTPS. If the field is omitted, browser Auth commands are accepted only when both the TCP peer and request Origin are loopback.

Production uses `__Secure-cyder_session` with `Secure`; explicit loopback development uses `cyder_session_dev` without the `__Secure-` prefix. Both are `HttpOnly`, `SameSite=Strict`, omit `Domain`, and use `Path=/api/auth`. Browser Auth POSTs require exact `Origin`, `Sec-Fetch-Site: same-origin`, `Content-Type: application/json`, and `X-Cyder-Auth: 1`. A reverse proxy must preserve the browser's real `Origin`, terminate TLS for production, and must not rely on `Host`, `Forwarded`, or `X-Forwarded-Proto` to infer the browser origin.

Changing `jwt_secret` is an intentional hard cutover: all browser sessions become invalid and every User must log in again. There is no previous-secret overlap or gradual JWT rotation. This does not invalidate downstream Proxy API keys, whose authentication is independent.

The historical step-18 login migration creates the sole `admin` User, retains the
previous administrator password verifier and TOTP/recovery state, and invalidates
old Manager sessions. Sign in again with username `admin`. Historical ordinary
Users need individual password initialization by the administrator. See the
[deployment cutover](docs/deployment.md#historical-user-login-and-fixed-route-upgrade-step-18)
for backups, rehearsal, fixed routes, and the rollback boundary. An older
R2.11 migration also cleared its own historical session format; those old
tokens are not compatible with the current login flow.

The current paired database chain has **26 steps**. Step 19 introduces User
Groups and the Key-count policy. Existing Users receive no automatic group;
configure and assign their groups before expecting model access. Retained Key
ACL rows remain historical evidence and no longer authorize requests. Existing
Keys stay valid when the new default limit of five is lower than their count.
Step 21 preserves identities, wallets, Keys, Groups, credentials and TOTP while
adding manager ↔ user conversion and all-identity TOTP. Conversion and admin
TOTP clear use separate one-use reauthentication approvals and invalidate only
the target's browser sessions/challenges/tickets. The unique admin cannot be
converted, disabled or deleted. Current step 27 preserves those identities and financial facts while removing the old statistics projections. Queries expose missing-money and quality coverage directly from retained facts. See [identity and permissions](docs/user-foundation.md),
[fact accounting](docs/home-usage-accounting.md), and
[connection examples](docs/connection-examples.md).
See the [User console and group-access guide](docs/user-console.md).
Step 20 adds encrypted personal sensitive-content policies and immutable summary
adjuncts; defaults enable no rules. See the [sensitive-content guide](docs/sensitive-content.md).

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

To replace a configured master key, set the new value as `encryption_key` and the existing value as `previous_encryption_key`, then restart. Before Axum begins serving requests, Cyder processes downstream, Provider, and User sensitive-content policy ciphertext in one database transaction. Matching Previous ciphertext is re-encrypted with Current; every non-deleted Provider credential must also authenticate, decrypt, and match its keyed fingerprint. All saved sensitive-content policies, including disabled ones, must decrypt and validate while preserving their logical revision and derived markers. Remove `previous_encryption_key` only after a successful startup. Unknown or damaged downstream ciphertext is preserved and becomes unavailable to Reveal, but an unknown, incomplete, damaged, or mismatched Provider credential or invalid saved sensitive-content policy rolls back the whole rotation and prevents startup.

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

Run native commands from the repository root:

| Command | Purpose |
| --- | --- |
| `cargo run -p cyder-api` | Run backend development server |
| `npm --prefix front install` | Install frontend development dependencies |
| `npm --prefix front ci` | Install locked frontend dependencies |
| `npm --prefix front run dev` | Run frontend development server |
| `cargo build --locked -p cyder-api --release` | Build backend release binary |
| `npm --prefix front run build` | Build frontend assets |
| `cargo test --locked --workspace` | Run backend workspace tests |
| `npm --prefix front test` | Run frontend state tests |
| `cargo check --locked --workspace --all-targets` | Compile all workspace targets |
| `cargo fmt --all -- --check` | Check Rust formatting |
| `cargo run --locked -p cyder-api --bin log_lint` | Run backend log lint |
| `npm --prefix front run i18n:check` | Check frontend translations |
| `npm --prefix front run security:check` | Check frontend security rules |
| `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick` | Run transform quality gate |
| `cargo bench --locked -p cyder-transform --bench transform_benchmark` | Run development transform benchmark |

Ignored PostgreSQL, real-browser, example-execution and capacity gates are
separate from the workspace suite; see [personal examples](docs/connection-examples.md),
[accounting acceptance](docs/home-usage-accounting.md) and [capacity](docs/capacity-acceptance.md).

## Main Routes

The listener uses fixed route roots:

### Management Console

- UI: `/app` and `/app/*`
- Auth and personal account: `/api/auth/*`, `/api/me`, and `/api/me/*`
- Personal console: `/app/account`, `/app/account/records`, `/app/account/statistics`, `/app/account/credit`, `/app/account/models`, `/app/account/keys`, `/app/account/sensitive-content`; profile at `/app/account/profile`
- Self API: `/api/me/overview`, `/api/me/statistics/home`, `/api/me/request-records*`, `/api/me/models*`, and `/api/me/keys*`
- Management API: `/api/admin/*`, with fixed admin/manager per-operation authorization
- Health and readiness: `/api/health` and `/api/ready`

### Gateway Endpoints

The recommended URLs have no version segment. The same operations are available
under an explicit protocol root and an aggregate root:

| Operation | Explicit URL | Aggregate URL |
| --- | --- | --- |
| Chat Completions | `/ai/openai/chat/completions` | `/ai/chat/completions` |
| Responses | `/ai/openai/responses` | `/ai/responses` |
| Anthropic Messages | `/ai/anthropic/messages` | `/ai/messages` |
| Gemini generation | `/ai/gemini/models/{id}:generateContent` | `/ai/models/{id}:generateContent` |
| Model list | `/ai/{openai,anthropic,gemini}/models` | `/ai/models` |
| Model detail | `/ai/{openai,anthropic,gemini}/models/{id}` | `/ai/models/{id}` |

Insert `/v1` after the explicit root or `/ai` for current aliases. Gemini model
list, detail, and actions also have `/v1beta` aliases at the explicit and
aggregate roots. Embeddings, Rerank, and Images generation/edit have OpenAI
explicit and aggregate URLs with the same unversioned and `/v1` pattern. The
former `/ai/responses/*` subtree is closed; `/ai/responses` is the aggregate
Responses operation.

An OpenAI style client with base URL `https://gateway.example/ai` can append
both `/chat/completions` and `/responses`. `.../ai/openai` is the fixed OpenAI
root and also exposes Responses. For clients that append `/v1/models` or
`/v1/messages` themselves, use `.../ai` or `.../ai/anthropic` as the base URL;
do not include `/v1` twice. A Google style client that appends
`/v1beta/models` uses `.../ai` or `.../ai/gemini`.

```bash
curl https://gateway.example/ai/chat/completions \
  -H 'Authorization: Bearer ISSUED_KEY' -H 'Content-Type: application/json' \
  -d '{"model":"provider/model","messages":[{"role":"user","content":"Hello"}]}'
curl https://gateway.example/ai/responses \
  -H 'Authorization: Bearer ISSUED_KEY' -H 'Content-Type: application/json' \
  -d '{"model":"provider/model","input":"Hello"}'
curl https://gateway.example/ai/messages \
  -H 'x-api-key: ISSUED_KEY' -H 'anthropic-version: 2023-06-01' \
  -H 'Content-Type: application/json' \
  -d '{"model":"provider/model","max_tokens":64,"messages":[{"role":"user","content":"Hello"}]}'
curl 'https://gateway.example/ai/v1beta/models/provider%2Fmodel:generateContent' \
  -H 'x-goog-api-key: ISSUED_KEY' -H 'Content-Type: application/json' \
  -d '{"contents":[{"role":"user","parts":[{"text":"Hello"}]}]}'
curl https://gateway.example/ai/models -H 'Authorization: Bearer ISSUED_KEY'
```

OpenAI and Responses accept Bearer or query `key`; Anthropic accepts
`x-api-key` or Bearer; Gemini accepts `x-goog-api-key`, query `key`, or Bearer.
Supported positions must contain the same nonempty key when combined; malformed
or conflicting values return 400. An explicit root fixes the response format.
For aggregate `/models` and `/v1/models`, `anthropic-version` or `x-api-key`
selects Anthropic, `x-goog-api-key` selects Gemini, and query `key` without
Authorization selects Gemini. Conflicting Anthropic and Gemini hints return 400.
Bearer alone, including Bearer plus a same-value query key, selects OpenAI.
Aggregate `/v1beta/models` is always Gemini. An Anthropic version header is a
format hint, not an additional version requirement.

Model lists use only names visible to the API key. OpenAI returns the full
sorted list. Anthropic supports `limit` (1–1000), `after_id`, and `before_id`;
Gemini supports `pageSize` (positive, capped at 1000) and `pageToken`. A Gemini
token binds to the current visible model objects and API key: permission or
directory changes require restarting at page one. The gateway reports unknown
creation time as epoch, unknown Gemini version as `unknown`, and unknown
Anthropic limits/capabilities as `null`; it does not fetch provider metadata.
Copy a Gemini model `name` such as `models/provider/model` directly into the
detail or action URL after the version prefix; do not add another `models/`.

The independent read-only account endpoint is `GET /ai/account/balance`. It is
not nested under a protocol family and accepts only the caller's issued Bearer
API key. See [Provider and User wallet balance queries](docs/provider-balance.md).

The `/v1` routes are current aliases, not redirects or a permanent
protocol-version claim. There is no
public `/ai/ollama/*` route and no native `/api/chat`, `/api/embed`,
`/api/generate`, or `/api/tags` gateway contract. See [Ollama through
OpenAI-Compatible](docs/ollama-openai-compatible.md) for the supported
`OPENAI_COMPATIBLE` recipe and the generated [Protocol Compatibility
Matrix](docs/protocol-compatibility.md) for exact routes, profiles, current
generation cells, utility boundaries, and evidence. Configuration, API
selection, image/Utility behavior, usage/cost boundaries, and retained upgrade
steps for the newest channels are in [CLIProxyAPI and
SiliconFlow](docs/cliproxyapi-siliconflow.md) and [OpenRouter and OpenCode
Zen](docs/openrouter-opencode-zen.md). xAI and New API Provider roots,
image/tool ownership, local pricing, and formal diagnostic boundaries are in
[xAI and New API](docs/xai-newapi.md).

### System Endpoints

- `GET /api/health` is dependency-free liveness and always returns HTTP 200 with
  `{"status":"ok"}` while the process can serve the handler.
- `GET /api/ready` returns HTTP 200 with `{"status":"ok"}` only when the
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

The public Proxy routes, including aggregate operations and Proxy 404/405 responses under the base path, allow browser calls from any Origin with GET/POST, mirrored request headers, exposed response headers, no credentials, and a 600-second preflight cache. Manager, System, account balance, and listener-root routes do not inherit this public CORS policy.

Client IP defaults to the TCP peer. To trust a reverse proxy, add only its canonical CIDR to `client_identity.trusted_proxy_cidrs`; the proxy must clear untrusted forwarding headers before generating `Forwarded` or `X-Forwarded-For`. Invalid metadata from a trusted peer is rejected rather than silently falling back.

`client_identity` is YAML-only startup configuration. `max_forwarded_hops` defaults to 8 and accepts 1 through 32; restart the server after changing either field.

See [Web Security and Client Identity](docs/web-security-client-identity.md) for the exact headers, cache/CORS matrix, configuration validation, resolution algorithm, Nginx/Caddy patterns, privacy rules, and troubleshooting steps.

## Testing Notes

Primary backend verification:

- `cargo fmt --all -- --check`
- `cargo check --locked --workspace --all-targets`
- `cargo test --locked --workspace`
- `cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick`

Run `cargo run --locked -p cyder-api --bin log_lint` for backend logging rules.
Workspace tests alone do not execute ignored PostgreSQL/browser/SDK gates.

Frontend verification:

- `npm --prefix front run i18n:check`
- `npm --prefix front test`
- `npm --prefix front run security:check`
- `npm --prefix front run build`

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
