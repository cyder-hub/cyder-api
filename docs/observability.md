# Observability Contract

This document describes Cyder's current structured logs, durable management records, operations notifications and unsupported tracing boundary. Structured logs remain an operator troubleshooting surface, not a persistent fact store, reliable audit trail or substitute for Request Evidence.

## Request identity

Every request on the explicit or aggregate public Proxy surface receives one gateway-owned
canonical `request_id`. The same value is returned as `X-Request-ID`, sent to
the selected upstream for business execution, attached to structured request events, and—when the
request reaches authenticated registered business execution—stored as the RequestRecord
public key. Caller-supplied `X-Request-ID` never replaces it.
Local model directory requests remain local and do not form RequestRecords.

The observation context is enriched only when stable facts form:

| Formation point | Field | Meaning |
| --- | --- | --- |
| Outer proxy middleware | `request_id` | Canonical gateway request UUID; always present on strict request events |
| Successful downstream authentication | `api_key_id` | Durable downstream API Key identity |
| Frozen execution plan | `logical_model_id` | Present only for Logical execution; absent for direct execution |
| Frozen execution plan | `provider_id` | Physical Provider identity |
| Frozen execution plan | `model_id` | Physical Model identity, including Logical execution |
| Frozen execution plan | `channel_type` | Code-owned Channel type |
| Frozen execution plan | `channel_api_id` | Stable API identity within the Channel type |
| Successful Provider credential selection | `provider_api_key_id` | Durable selected Provider API Key identity |

Identity is monotonic: a formed identity cannot be changed, and an unavailable
identity is omitted. Logs must not fill missing identities with `0`, an empty
string, `unknown`, `none`, or another placeholder. In particular:

- authentication and route/extractor failures have `request_id` but no target
  identity and do not form a RequestRecord;
- Provider credential selection failure retains the already-frozen Provider,
  Model, Channel type, and Channel API identities but omits
  `provider_api_key_id`;
- direct and Logical execution both carry the physical `model_id`, while only
  Logical execution carries `logical_model_id`.

Tokio workers used by streaming transport, response Body cleanup, lease
cleanup, and evidence finalization explicitly re-enter the same observation
context. They do not generate another Request ID.

## Unsupported tracing headers

Cyder 1.0 does not implement W3C Trace Context, distributed spans, or an OTLP
exporter. The exact request Header names `traceparent`, `tracestate`, and
`baggage` are therefore unsupported and untrusted:

- downstream requests carrying them continue normally, but every value is
  silently removed during upstream materialization and again immediately before
  the one real upstream dispatch;
- Request Patch `SET` and `REMOVE` rules reject those targets after
  case-insensitive normalization, including persisted legacy input revalidated
  at runtime;
- similarly named Headers such as `x-traceparent` and `baggage-item` are not
  part of this rule;
- the names, counts, and values are not copied to responses, structured logs,
  Metrics, RequestRecords, or Diagnostic Events.

This boundary is independent of the gateway-owned `X-Request-ID`. Cyder still
creates and forwards that canonical troubleshooting identity; it does not
interpret it as a Trace ID or derive it from a tracing Header.

## Structured event format and ownership

Backend logging uses `cyder_tools::log` and emits line-oriented `event=<key>`
records. `server/src/logging.rs` owns formatting, observation scope, field
merging, and level dispatch. `server/src/logging/contract.rs` owns the strict
Proxy schema registry, typed identities, and the exactly-once completion latch.
Proxy modules own the facts supplied at their actual lifecycle boundaries.

Before a strict event reaches either the logger or the test observer, its
required, optional, duplicate, and unknown fields are validated. Invalid
strict events are rejected rather than partially emitted. The current strict
registry contains exactly these 11 keys:

| Event | Required emitted fields | Optional emitted fields |
| --- | --- | --- |
| `proxy.request_received` | `request_id`, `downstream_protocol`, `query_param_count` | none |
| `auth.request_accepted` | `request_id`, `api_key_id`, `downstream_protocol`, `credential_position` | none |
| `auth.request_rejected` | `request_id`, `downstream_protocol`, `error_code`, `stage`, `response_visibility` | `credential_position` |
| `proxy.execution_plan_selected` | `request_id`, `api_key_id`, `provider_id`, `model_id`, `channel_type`, `channel_api_id`, `operation`, `resolution_namespace`, `downstream_protocol`, `upstream_protocol`, `selection_reason` | `logical_model_id`, `logical_model_version_no` |
| `proxy.execution_plan_build_failed` | `request_id`, `api_key_id`, `downstream_protocol`, `operation`, `failure_kind`, `error_code`, `stage` | none |
| `proxy.transform_summary` | `request_id`, `api_key_id`, `provider_id`, `model_id`, `channel_type`, `channel_api_id`, `segment`, `downstream_protocol`, `upstream_protocol`, `total_fact_count`, `internal_retained_count`, `internal_dropped_count`, `issue_group_retained_count`, `issue_omitted_fact_count`, `omitted_fatal_issue_fact_count`, `omitted_reject_issue_fact_count`, `omitted_major_loss_issue_fact_count`, `omitted_observation_degraded_issue_fact_count`, `omitted_minor_loss_issue_fact_count`, `highest_outcome` | `logical_model_id`, `provider_api_key_id` |
| `proxy.transform_failure` | all `proxy.transform_summary` required fields plus `failure_origin`, `failure_phase`, `semantic_unit`, `reason_code` | `logical_model_id`, `provider_api_key_id` |
| `proxy.error_response` | `request_id`, `downstream_protocol`, `error_code`, `stage`, `response_visibility`, `error_http_status`, `operator_message` | `api_key_id`, `logical_model_id`, `provider_id`, `model_id`, `channel_type`, `channel_api_id`, `provider_api_key_id`, `timeout_phase`, `upstream_status`, `upstream_payload_kind`, `upstream_captured_bytes`, `upstream_limit_bytes`, `upstream_truncated` |
| `proxy.http_response_ready` | `request_id`, `downstream_protocol`, `downstream_http_status`, `duration_ms` | `api_key_id`, `logical_model_id`, `provider_id`, `model_id`, `channel_type`, `channel_api_id`, `provider_api_key_id` |
| `proxy.stream_failure_observed` | same required fields as `proxy.error_response` | same optional fields as `proxy.error_response` |
| `proxy.request_completed` | `request_id`, `request_status`, `stage`, `duration_ms`, `downstream_protocol` | `api_key_id`, `logical_model_id`, `provider_id`, `model_id`, `channel_type`, `channel_api_id`, `provider_api_key_id`, `operation`, `requested_response_mode`, `actual_response_mode`, `downstream_http_status`, `response_visibility`, `upstream_protocol`, `error_code` |

The registry is a current hard-cut contract: old event keys and fields are not
dual-written or adapted. Changes must update the code registry, lint rules,
tests, and this document together.

## Request terminal semantics

`proxy.http_response_ready` means Axum has formed an HTTP response. It is a
Debug lifecycle event and is deliberately not terminal: an SSE Body may later
complete, fail, be cancelled, or be dropped.

`proxy.request_completed` is the only request terminal log event. The request
observation context owns an atomic completion latch shared by the Request
Evidence terminal edge and early paths that never form Evidence. Exactly one
caller wins. The event appears only after the true success, error, or
cancellation outcome is known.

The terminal level is derived from typed outcome facts:

| Outcome | Level |
| --- | --- |
| `SUCCESS` | Info |
| `CANCELLED` | Info |
| Expected client/control rejection, including authentication, permission, invalid request, governance limits, route not found, and method not allowed | Info |
| Upstream, protocol-transform, Provider-configuration, billing-availability, timeout, or downstream-send failure | Warning |
| Internal server failure, or an unclassified failure without a usable sub-500 downstream status | Error |

The terminal event never includes `operator_message`. A sanitized
`operator_message` is permitted only on `proxy.error_response` and
`proxy.stream_failure_observed`, where it comes from the typed `ProxyError`
projection. It must not contain raw upstream bodies, raw HTTP/S3 SDK errors,
credentials, full URLs, Prompt/Response content, or caller-controlled display
text.

## Data minimization

Structured logs must not contain:

- Prompt, Response, request/response Body, tool/media Payload, or arbitrary
  request-derived key/context values;
- Body, Artifact, or object hashes and Local/S3 locators;
- Secrets, cookies, authentication Header values, Provider credentials, or
  Manager token/TOTP/recovery material;
- complete URLs, query parameter values, header maps, raw HTTP client errors,
  raw upstream error bodies, or full SDK errors;
- client-supplied `traceparent`, `tracestate`, or `baggage` names, counts, or
  values;
- caller `X-Client-Request-ID`, requested/public model text, Provider/Model/API
  Key names, Provider Credential text, descriptions, or source base URLs;
- ambiguous identity fields such as `source_id`, `provider_key_id`, or
  `target_id`; use the fixed identity vocabulary above;
- generic `error` or `message` fields; use a typed `error_code`, `reason_code`,
  `stage`, `failure_kind`, status, counter, or the two dedicated
  `operator_message` events;
- Request Attempt, Candidate, Model Route, Retry, execution Fallback, Replay,
  or Request Bundle identities/events. Those execution contracts are retired.

`request_id` is the one allowed high-cardinality request anchor for logs. It is
not a metrics label and is not a W3C Trace ID.

## Manager mutation events

Manager write services emit ordinary best-effort Info events after the
database mutation and configured cache invalidations have been processed. The
event registry and exact required/optional fields live in
`server/src/service/admin/event.rs`; the mutation runner's test sink is used to
verify commit/invalidation/event ordering.

These events use stable entity IDs, operations, revisions, booleans, bounded
counters, enums, and state transitions. They omit mutable names, descriptions,
URLs, secrets, raw errors, and ambiguous target IDs. Pricing Adjustment events
carry their stable `pricing_adjustment_id` and owning `model_id`.

Manager mutation events are not durable audit records. They are not guaranteed
delivery, persistence, ordering across processes, retention, queryability,
security evidence, billing evidence, or governance input. Immutable domain
facts and Request Evidence retain their existing owners. Management writes separately use durable [operation audit](operation-audit.md) records with same-transaction business commits and sensitive-read release barriers; these ordinary log events do not satisfy that contract.

## Troubleshooting workflow

1. Start with the `X-Request-ID` returned to the downstream caller.
2. Filter structured logs by `request_id` and find the single
   `proxy.request_completed` event.
3. Use its typed `request_status`, `stage`, `error_code`, response mode/status,
   and currently formed entity IDs to narrow the owner.
4. For authenticated registered operations, open the RequestRecord with the
   same ID for immutable timing, diagnostics, Usage/Cost/Credit facts, and
   Artifact metadata. Logs do not replace those facts.
5. Use `proxy.error_response` or `proxy.stream_failure_observed` only for the
   bounded typed error projection; do not expect raw upstream data there.

## Verification

The main regression entry points are:

```bash
cargo test --locked -p cyder-api logging:: --lib
cargo test --locked -p cyder-api direct_execution_regression::observability --lib
cargo test --locked -p cyder-api observability_boundary --lib
cargo test --locked -p cyder-api direct_execution_regression::streaming::cancellation --lib
cargo test --locked -p cyder-api direct_execution_regression::logical_model --lib
cargo run --locked -p cyder-api --bin log_lint
```

The observability integration module covers OpenAI, Responses, Anthropic, and
Gemini across Success, upstream Error, and Streaming cancellation, plus early
identity absence, Provider credential failure, Direct/Logical identity,
response Body Drop, concurrent isolation, and a representative Manager
mutation.

R8.2 supplies the optional current-process Prometheus endpoint, and R8.3 owns
the unsupported tracing-Header boundary plus System liveness/readiness. R8.4
owns the remaining Transform diagnostics operations work. None turns these logs
into a persistent event bus, a Trace/OTLP implementation, or a route back to
retired execution identities.

## Durable operations and external monitoring

The current product has 12 supervised tasks. `ops_event_evaluation` and `ops_notification_delivery` are always-resident DEGRADABLE owners alongside the retained execution/runtime owners and `performance_log_writer`. They evaluate retained request/financial facts and current runtime observations; they never call models as probes. Unknown, stale, no-samples, disabled, silenced and restarted observations do not establish recovery. See [operations notifications](operations-notifications.md).

Use the management operation-record page for durable Actor/target/phase history and the operations event/delivery pages for lifecycle, admission and attempt results. A known commit is not a synchronized cache receipt; READ_STARTED is not complete client receipt; SMTP acceptance is not recipient receipt. Current business permissions still restrict these reads.

The [Prometheus contract](prometheus-metrics.md) and [Grafana/Prometheus assets](../deploy/observability/README.md) expose current-process low-cardinality observations. They never replay persistent history. An external monitor can observe a missing scrape while the gateway cannot send its own notification; scrape failure alone cannot prove whether the process, network or credentials failed. Assets are validated static examples and do not deploy an external system or add a new product probe.

## Persistent performance observations

Default-enabled bounded JSONL files persist under `<data-dir>/logs/performance` and include server, database and authenticated browser timing. The admin settings page exposes collection/loss status and UTC-range `.jsonl.gz` export. Queue, rotation, retention and export limits are startup-only; no performance table is created. See [performance logs](performance-logs.md) for fields, loss semantics and export interpretation.
