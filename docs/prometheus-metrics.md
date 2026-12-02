# Prometheus Metrics Contract

Cyder exposes an optional OpenMetrics endpoint for low-cardinality signals
observed by the current server process. It is an operator-facing machine
interface, not a Manager API, a health decision, or a persistent analytics
source.

The implementation is owned by `server/src/service/metrics/process` and
`server/src/controller/prometheus.rs`. Management and personal statistics independently read saved ordinary columns;
there is no metrics rollup table or history replay owner.

## Enablement and access

The startup-only configuration is:

```yaml
prometheus:
  enabled: false
  secret: null
  # secret: "replace-with-an-independent-32-byte-or-longer-secret"
```

- `enabled=false` is the default and does not register the route; `GET
  /metrics` returns `404`.
- `enabled=true` registers `GET /metrics` at the listener root. The path is
  fixed and is outside `/app`, `/api`, and `/ai`.
- A configured `secret` must contain 32 through 256 bytes of non-whitespace
  printable ASCII. The only accepted credential form is exactly one
  `Authorization: Bearer <secret>` header. Manager credentials, downstream API
  keys, query parameters, cookies, Basic auth, duplicate headers, and extra
  tokens are rejected.
- With `secret: null`, access is anonymous and the process emits one
  `startup.prometheus_anonymous_access_enabled` warning after the listener is
  bound. The warning contains only the actual listener address and fixed path.

The endpoint shares the configured `host:port`. Because the default host is
`0.0.0.0`, anonymous mode can expose operational data to every network that can
reach the listener. Cyder does not add TLS or a separate metrics listener;
operators own firewall, container-network, reverse-proxy, and TLS isolation.

Successful scrapes return `200`, OpenMetrics 1.0 UTF-8 content type, `no-store`,
`nosniff`, and one final `# EOF`. Authentication failures return bounded `401`
with `WWW-Authenticate: Bearer`; overload and timeout return bounded `503`;
encode failure or panic returns bounded `500`. Failure responses never contain
partial exposition or the configured secret.

## Resource and failure boundary

Each AppState owns an independent Registry and exporter. There is no static
global Registry. At most one blocking encode job may run; a second scrape is
rejected immediately. Encode has a fixed two-second HTTP timeout, but the
blocking job retains its single permit until it actually exits, so timed-out
jobs cannot accumulate.

Metric recording is best effort. Recorder and collector failure must not alter
Proxy responses, Evidence admission or persistence, Usage, Cost, credit, or
Artifact behavior. A successful scrape records its own result only after its
body was encoded, so that `result="success"` observation is first visible on a
later successful scrape.

## Process, reset, and absence semantics

- Counters, Histograms, in-flight Gauges, and entity budgets describe only this
  process. Restart creates a new Registry and standard Prometheus counter reset.
  Use `cyder_api_process_start_time_seconds` to identify the process boundary.
- No collector reads, replays, or repairs database rollups. Starting a new
  AppState against an existing database does not recreate prior request, Usage,
  Cost, Transform, or Provider/Channel-API samples.
- Fixed business label sets are created only by a real observation. Missing
  facts and unknown optional Runtime values are absent, not zero.
- A domain-known quantity or amount of zero creates a real zero sample. Fixed
  current Snapshot values and the three entity-budget state families also
  expose known zero values.
- Lifecycle metrics expose only the current `state` with value `1`; they do not
  manufacture zero-valued samples for other states.

## Core and request catalog

All names use the `cyder_api_` prefix. Counter names below include the final
`_total` suffix; Histogram names show their base and produce the standard
`_bucket`, `_sum`, and `_count` series.

| Metric | Type | Labels | Meaning |
| --- | --- | --- | --- |
| `cyder_api_process_start_time_seconds` | Gauge | none | Unix time when this AppState process Registry was created |
| `cyder_api_prometheus_scrapes_total` | Counter | `result` | Scrape result: `success`, `unauthorized`, `overloaded`, `timeout`, or `encode_error` |
| `cyder_api_prometheus_entity_budget_exceeded` | Gauge | `family` | Known `0` initially; sticky `1` after `requests`, `errors`, or `duration` exceeds its budget |
| `cyder_api_prometheus_entity_budget_overflows_total` | Counter | `family` | One overflow transition at most per family and process |
| `cyder_api_prometheus_recording_failures_total` | Counter | `component,reason` | Best-effort metric failures; reason is `counter_overflow` or `internal_error` |
| `cyder_api_proxy_requests_started_total` | Counter | `downstream_protocol` | Requests entering the outer OpenAI, Responses, Anthropic, or Gemini protocol surface |
| `cyder_api_proxy_requests_completed_total` | Counter | `downstream_protocol,operation,status,stage` | Exactly-once terminal observation from the request completion latch |
| `cyder_api_proxy_request_errors_total` | Counter | `downstream_protocol,stage,error_code` | Error terminal observations only |
| `cyder_api_proxy_request_duration_seconds` | Histogram | `downstream_protocol,operation,status` | Full request lifetime, including streaming lifetime |
| `cyder_api_proxy_requests_in_flight` | Gauge | `downstream_protocol` | Live outer-surface requests; completion or the Context drop backstop releases it |
| `cyder_api_provider_channel_api_requests_total` | Counter | `provider_id,channel_type,api_id,result` | Terminal requests after a frozen Provider Channel API target exists |
| `cyder_api_provider_channel_api_errors_total` | Counter | `provider_id,channel_type,api_id,error_code` | Error terminal requests after a frozen Provider Channel API target exists |
| `cyder_api_provider_channel_api_request_duration_seconds` | Histogram | `provider_id,channel_type,api_id` | Full target-bound request lifetime |

`operation` is one of `generation`, `embedding`, `rerank`, `count_tokens`,
`models_list`, or the pre-routing value `unresolved`. `status` and `result` are
`success`, `error`, or `cancelled`. Protocol, stage, and error values come from
closed typed adapters; a missing error code is `unclassified`. HTTP status,
stream mode, response visibility, API Key, Provider Credential, Model, Logical Model,
request identity, names, URLs, and arbitrary input are not labels.

Recording-failure `component` is restricted to `prometheus`, `proxy`,
`provider_api`, `usage`, `cost`, `governance`, or `transform`.

Both request-duration Histograms use explicit buckets at 0.025, 0.05, 0.1,
0.25, 0.5, 1, 2.5, 5, 10, 30, 60, 120, 300, and 600 seconds.

### Provider/Channel-API series budgets

The three entity families have independent, non-configurable limits of 4096
actual series per process:

- request and error label sets cost one series;
- one duration `(provider_id,channel_type,api_id)` label set costs 17 series: 14 explicit
  buckets, `+Inf`, sum, and count;
- updating an existing label set consumes no additional budget;
- when a new label set would exceed its family budget, it is rejected and the
  entire affected family immediately stops recording and exposing all entity
  detail for the remainder of the process;
- the other entity families and all global metrics continue normally.

Only positive decimal Provider IDs are dynamic labels; Channel types and API
IDs come from the closed code-owned definition registry. There is no
Top N, LRU, eviction, silent truncation, runtime budget setting, or recovery
before process restart.

## Frozen fact catalog

These Counters observe frozen terminal facts before asynchronous Writer
admission. Persistence retries do not record those observations again.

| Metric | Labels | Meaning |
| --- | --- | --- |
| `cyder_api_usage_facts_total` | `billability,completeness,finality` | One observation for each dispatched terminal request |
| `cyder_api_usage_meter_observations_total` | `meter,billability,state` | Semantic observation state for each canonical meter |
| `cyder_api_usage_quantity_total` | `meter,billability,source` | Known provider-reported or exact-derived quantities only; known zero is retained |
| `cyder_api_cost_facts_total` | `billing_mode,rating_status` | One dispatched request observation with aggregate pricing status |
| `cyder_api_cost_amount_picos_total` | `currency,amount_kind` | Saved owner pricing P in its original currency, labeled `calculated` or `known_subtotal` |
| `cyder_api_governance_rejections_total` | `dimension` | Typed governance rejection facts |
| `cyder_api_governance_failures_total` | `failure` | Typed governance observation failures |
| `cyder_api_transform_segment_outcomes_total` | `downstream_protocol,upstream_protocol,segment,outcome` | Native status for each executed request/response side; `NOT_EXECUTED` creates no sample |

Usage meter labels are `token` and `image`. Each saved primary/tool usage item
contributes an observation; unavailable values do not add a quantity. States are
`known_provider_reported`, `known_gateway_observed` and `unavailable`. Known
quantity sources are `provider_reported`, `gateway_observed`,
`contract_guaranteed` and `calculated_residual`; known zero remains valid.

Billability is `billable|not_billable`, completeness is `complete|partial`, and
finality is `final|non_final`. Billability describes dispatch plus wallet policy,
not a posted debit. Billing mode is `free|metered|mixed`; aggregate pricing status
is `rated|partially_rated|unrated|rating_failed|not_billable`. Despite their
`cost` metric name, amount counters observe saved owner pricing P. Exact cost
participation, P/W/U totals and ledger debits must come from the authenticated
records/statistics APIs, not floating-point Prometheus counters. Currency labels
are `USD|CNY`.

Governance dimensions are `user_enabled|rpm|concurrency`; failure is
`runtime_state_unavailable`. Transform segment is
`request|non_stream_response|stream_response`, and outcome is
`passthrough|converted|lossy|rejected|error|unknown`. A `NOT_EXECUTED` side adds no
sample. Transform metrics expose no issue text, raw counts, semantic units,
phase, action, reason code or failure origin.

## Runtime Snapshot catalog

Each scrape synchronously reads exactly one in-memory Snapshot from the
Evidence Writer, Artifact Writer, Database Runtime, and fixed Task Supervisor.
These collectors do not perform async work, readiness probes, backend health
checks, or database history queries.

For compactness, names in the following tables omit the common `cyder_api_`
prefix. Listed Counter bases receive `_total`; timestamp Gauges receive the
shown final `_seconds` suffix.

### Supervised tasks

| Metric | Type | Labels or condition |
| --- | --- | --- |
| `supervised_task_state` | Gauge | `task_id,policy,state`; exactly one current state with value `1` for each of the eight fixed tasks |
| `supervised_task_last_success_timestamp_seconds` | Gauge | `task_id`; absent until a successful task tick is known |
| `supervised_task_last_failure_timestamp_seconds` | Gauge | `task_id,category`; absent until a failure is known and exposes only the most recent category |
| `supervised_task_failures_total` | Counter | `task_id,category`; absent while the corresponding in-process count is zero |

The `task_id` catalog is fixed in this exact order:

| Order | `task_id` | Policy |
| --- | --- | --- |
| 1 | `request_evidence_persistence` | `CRITICAL` |
| 2 | `request_artifact_writer` | `DEGRADABLE` |
| 3 | `request_artifact_reconciler` | `DEGRADABLE` |
| 4 | `catalog_memory_cache_cleanup` | `DEGRADABLE` |
| 5 | `fx_rate_refresh` | `DEGRADABLE` |
| 6 | `credit_replenishment` | `DEGRADABLE` |
| 7 | `manager_session_cleanup` | `DEGRADABLE` |
| 8 | `performance_log_writer` | `DEGRADABLE` |

`policy` is
`CRITICAL|DEGRADABLE`; `state` is
`DISABLED|STARTING|RUNNING|DEGRADED|FAILED|STOPPING|STOPPED`; and `category` is
`TICK_FAILED|UNEXPECTED_RETURN|PANIC|JOIN_FAILED`. Millisecond timestamps are
converted exactly to seconds. A scrape adds at most 56 supervised-task series:
8 current states, 8 success times, 8 latest-failure times, and 32 category
counters. It does not expose summary, `started_at`, restart counts, health,
readiness, raw errors, panic payloads, Join errors, thread names, or task
history.

### Evidence Writer

| Type | Metrics | Labels or condition |
| --- | --- | --- |
| Gauge | `evidence_writer_lifecycle` | current `state=1` |
| Gauge | `evidence_writer_queue_capacity`, `evidence_writer_queue_depth`, `evidence_writer_queue_high_water`, `evidence_writer_buffer_capacity_bytes`, `evidence_writer_buffered_bytes`, `evidence_writer_buffered_bytes_high_water`, `evidence_writer_admission_waiters`, `evidence_writer_admission_waiters_high_water`, `evidence_writer_in_flight`, `evidence_writer_in_flight_high_water`, `evidence_writer_finalizations_active`, `evidence_writer_finalizations_high_water` | known current values, including zero |
| Counter | `evidence_writer_enqueued_total`, `evidence_writer_inserted_total`, `evidence_writer_already_persisted_total`, `evidence_writer_conflicts_total`, `evidence_writer_retry_attempts_total`, `evidence_writer_retry_exhausted_total`, `evidence_writer_permanent_failures_total`, `evidence_writer_worker_panics_total` | none |
| Counter | `evidence_writer_gaps_total` | `reason` |
| Gauge | `evidence_writer_last_success_timestamp_seconds`, `evidence_writer_last_error_timestamp_seconds`, `evidence_writer_last_recovery_timestamp_seconds` | absent until known |

Recent gap samples, Request IDs, flush/drain reports, and arbitrary error detail
are excluded.

### Artifact Writer

| Type | Metrics | Labels or condition |
| --- | --- | --- |
| Gauge | `artifact_writer_lifecycle`, `artifact_writer_accepting` | current `state=1`; accepting is known boolean |
| Gauge | `artifact_writer_queue_capacity`, `artifact_writer_queue_depth`, `artifact_writer_queue_high_water`, `artifact_writer_plaintext_buffer_capacity_bytes`, `artifact_writer_buffered_plaintext_bytes`, `artifact_writer_buffered_plaintext_bytes_high_water`, `artifact_writer_buffered_s3_compressed_bytes`, `artifact_writer_buffered_s3_compressed_bytes_high_water`, `artifact_writer_in_flight`, `artifact_writer_in_flight_high_water`, `artifact_writer_active_stream_sessions`, `artifact_writer_active_stream_sessions_high_water`, `artifact_writer_queued_stream_batches`, `artifact_writer_queued_stream_batches_high_water`, `artifact_writer_buffered_stream_batch_bytes`, `artifact_writer_buffered_stream_batch_bytes_high_water`, `artifact_writer_disk_reserved_bytes`, `artifact_writer_disk_reserved_bytes_high_water`, `artifact_writer_stream_disk_reserved_bytes`, `artifact_writer_stream_disk_reserved_bytes_high_water`, `artifact_writer_disk_free_threshold_bytes`, `artifact_writer_reconciliation_cursor_generation` | known current values, including zero |
| Gauge | `artifact_writer_disk_free_bytes` | absent until known |
| Gauge | `artifact_writer_last_backend_error` | absent until known; controlled `class=1` |
| Counter | `artifact_writer_success_total`, `artifact_writer_failure_total`, `artifact_writer_reconciliation_passes_total`, `artifact_writer_reconciliation_examined_total`, `artifact_writer_reconciliation_deleted_total`, `artifact_writer_reconciliation_missing_total`, `artifact_writer_reconciliation_corrupt_total`, `artifact_writer_reconciliation_errors_total` | none |
| Counter | `artifact_writer_failures_total`, `artifact_writer_backend_errors_total`, `artifact_writer_stream_outcomes_total`, `artifact_writer_stream_partial_total` | controlled `reason`, `class`, or `outcome` |
| Gauge | `artifact_writer_last_success_timestamp_seconds`, `artifact_writer_last_error_timestamp_seconds`, `artifact_writer_last_recovery_timestamp_seconds`, `artifact_writer_reconciliation_last_run_timestamp_seconds` | absent until known |

Paths, object keys, hashes, bucket/endpoint topology, and credentials are
excluded.

### Database Runtime

| Metric | Type | Labels or condition |
| --- | --- | --- |
| `database_runtime_active`, `database_runtime_waiting`, `database_runtime_waiting_foreground`, `database_runtime_shutting_down` | Gauge | `backend=sqlite|postgres` |
| `database_runtime_failures_total` | Counter | `backend,reason`; reason is `queue_rejected`, `acquire_timeout`, `operation_deadline_exceeded`, or `execution_error` |
| `database_runtime_last_success_timestamp_seconds`, `database_runtime_last_error_timestamp_seconds`, `database_runtime_last_recovery_timestamp_seconds` | Gauge | `backend`; absent until known |

Scraping is read-only and never aggregates persistent database facts.

## External monitoring

Reference [Grafana/Prometheus assets](../deploy/observability/README.md) retain
scrape availability, task/Evidence/runtime/failure and latency signals. Their process P95 uses coarse Prometheus buckets, which
differ from the request-statistics integer histogram intervals and their
sample/coverage semantics. Assets are static examples validated with pinned Prometheus3.5.0;
they do not deploy monitoring or infer health from absent samples.

## Ownership and probes

The exporter excludes API Key, Provider Credential, Model, Logical Model,
Request ID, names, URLs, bodies, Secrets and arbitrary diagnostic context from
labels and values. It adds no management Metrics API, dynamic configuration,
reset endpoint, persistent table, trace or OTLP exporter. Its supervision catalog
has eight tasks. Wallet balances remain database-owned; see
[Backend architecture](backend-architecture.md).

`/api/health` and `/api/ready` own liveness/readiness. A scrape never invokes
those endpoints or their database probe. Raw component observations cannot
establish universal health: readiness checks an immediate database probe and
Evidence Writer `OPEN`, rather than queue depth, counters, Artifact state or
Redis availability.

Code-owned `channel_type` labels cover the 18 registered Sources and share the
bounded Provider/API series budget. The four wire families remain independent
of Source branding. Counters describe current-process observations and never
replay saved requests. Pricing and cost values use immutable saved financial
facts, rather than platform-reported allowance or plan prices.
