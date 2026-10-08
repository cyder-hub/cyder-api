# Prometheus Metrics Contract

Cyder exposes an optional OpenMetrics endpoint for low-cardinality signals
observed by the current server process. It is an operator-facing machine
interface, not a Manager API, a health decision, or a persistent analytics
source.

The implementation is owned by `server/src/service/metrics/process` and
`server/src/controller/prometheus.rs`. The existing `MetricsService` and its
database rollups remain a separate historical read-model domain.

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
`provider_api`, `usage`, `cost`, `governance`, `transform`, or
`metrics_reconciliation`.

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

These Counters are recorded from immutable facts after Evidence is frozen and
before asynchronous writer admission. Writer retry and historical
reconciliation do not record them again.

| Metric | Labels | Meaning |
| --- | --- | --- |
| `cyder_api_usage_facts_total` | `billability,completeness,finality` | One sample update for each present UsageFact |
| `cyder_api_usage_meter_observations_total` | `meter,billability,state` | Semantic observation state for each canonical meter |
| `cyder_api_usage_quantity_total` | `meter,billability,source` | Known provider-reported or exact-derived quantities only; known zero is retained |
| `cyder_api_cost_facts_total` | `billing_mode,rating_status` | One sample update for each present immutable CostFact |
| `cyder_api_cost_amount_picos_total` | `currency,amount_kind` | Known `calculated` or `known_subtotal` picos only |
| `cyder_api_governance_rejections_total` | `dimension` | Typed governance rejection facts |
| `cyder_api_governance_failures_total` | `failure` | Typed governance observation failures |
| `cyder_api_transform_segment_outcomes_total` | `downstream_protocol,upstream_protocol,segment,outcome` | Highest typed outcome for each recorded Transform segment summary |

Usage meters are `token.uncached_input`, `token.cache_write`,
`token.cache_read`, `token.output`, `request.count`, `image.input_count`, and
`image.output_count`. Observation state is
`known_provider_reported`, `known_derived_exact`, `unavailable`, or
`not_applicable`; quantity source is only `provider_reported` or
`derived_exact`.

Currency is the frozen three-letter ISO 4217 code. Prometheus floating-point
transport is an operations signal, not the authoritative financial interface;
immutable UsageFact and CostFact data retain that role. Transform exports only
segment and highest outcome, never issue text, raw counts, semantic-unit detail,
phase, action, reason code, or failure origin.

The remaining fact label values are closed: billability is
`billable|not_billable`, completeness is `complete|partial`, finality is
`final|non_final`, billing mode is `free|metered`, and rating status is
`rated|partially_rated|unrated|rating_failed|not_billable`. Governance dimension
uses `rpm|concurrency` for current User admission. The diagnostic enum
retains `daily_requests|daily_tokens|monthly_tokens` to decode historical
evidence, but current requests do not emit those dimensions. Its current
failure value is `runtime_state_unavailable`. Transform segment is
`request|non_stream_response|stream_response`, and outcome is
`passthrough|lossless|controlled_loss_minor|controlled_loss_major|explicit_reject|fatal_error|observation_degraded`.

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
| `supervised_task_state` | Gauge | `task_id,policy,state`; exactly one current state with value `1` for each of the 13 fixed tasks |
| `supervised_task_last_success_timestamp_seconds` | Gauge | `task_id`; absent until a successful task tick is known |
| `supervised_task_last_failure_timestamp_seconds` | Gauge | `task_id,category`; absent until a failure is known and exposes only the most recent category |
| `supervised_task_failures_total` | Counter | `task_id,category`; absent while the corresponding in-process count is zero |

The `task_id` catalog is fixed in this exact order:

| Order | `task_id` | Policy |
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

`policy` is
`CRITICAL|DEGRADABLE`; `state` is
`DISABLED|STARTING|RUNNING|DEGRADED|FAILED|STOPPING|STOPPED`; and `category` is
`TICK_FAILED|UNEXPECTED_RETURN|PANIC|JOIN_FAILED`. Millisecond timestamps are
converted exactly to seconds. A scrape adds at most 91 supervised-task series:
13 current states, 13 success times, 13 latest-failure times, and 52 category
counters. It does not expose summary, `started_at`, restart counts, health,
readiness, raw errors, panic payloads, Join errors, thread names, or task
history.

### Evidence Writer

| Type | Metrics | Labels or condition |
| --- | --- | --- |
| Gauge | `evidence_writer_lifecycle` | current `state=1` |
| Gauge | `evidence_writer_queue_capacity`, `evidence_writer_queue_depth`, `evidence_writer_queue_high_water`, `evidence_writer_buffer_capacity_bytes`, `evidence_writer_buffered_bytes`, `evidence_writer_buffered_bytes_high_water`, `evidence_writer_admission_waiters`, `evidence_writer_admission_waiters_high_water`, `evidence_writer_in_flight`, `evidence_writer_in_flight_high_water`, `evidence_writer_finalizations_active`, `evidence_writer_finalizations_high_water`, `evidence_writer_notification_pending` | known current values, including zero |
| Counter | `evidence_writer_enqueued_total`, `evidence_writer_inserted_total`, `evidence_writer_already_persisted_total`, `evidence_writer_conflicts_total`, `evidence_writer_retry_attempts_total`, `evidence_writer_retry_exhausted_total`, `evidence_writer_permanent_failures_total`, `evidence_writer_worker_panics_total` | none |
| Counter | `evidence_writer_gaps_total`, `evidence_writer_notifications_total` | `reason` or `outcome` |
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

### Database Runtime and Metrics Reconciliation

| Metric | Type | Labels or condition |
| --- | --- | --- |
| `database_runtime_active`, `database_runtime_waiting`, `database_runtime_waiting_foreground`, `database_runtime_shutting_down` | Gauge | `backend=sqlite|postgres` |
| `database_runtime_failures_total` | Counter | `backend,reason`; reason is `queue_rejected`, `acquire_timeout`, `operation_deadline_exceeded`, or `execution_error` |
| `database_runtime_last_success_timestamp_seconds`, `database_runtime_last_error_timestamp_seconds`, `database_runtime_last_recovery_timestamp_seconds` | Gauge | `backend`; absent until known |
| `metrics_reconciliation_ticks_total` | Counter | `result=success|degraded`; absent before a real worker tick |
| `metrics_reconciliation_records_total` | Counter | `outcome=processed|skipped|failed`; zero outcomes are not manufactured |
| `metrics_reconciliation_last_tick_timestamp_seconds` | Gauge | absent before the first real worker tick |

The reconciliation metrics observe the existing historical worker after a tick
returns. Scraping never asks that worker or the database to count pending work.
When the historical metrics worker is disabled, all three reconciliation
families remain absent.

## Operations observation catalog

The current process additionally exports the following fixed-cardinality families. Rule evaluations/admissions/finished transport attempts are observed once in this process; persistent history is never replayed into these counters. Durable test-command replay and existing dedup admissions do not increment new-admission counters. SMTP `accepted` means relay acceptance, not mailbox receipt; `unknown` can lead to duplicates on retry.

| Metric | Kind | Labels / meaning |
| --- | --- | --- |
| `cyder_api_operations_rule_evaluations_total` | Counter | Fixed seven `rule` values, `observation` (`fresh`, `no_samples`, `unavailable`, `building`) and `verdict` (`fault`, `healthy`, `observe`); no scope identity |
| `cyder_api_operations_notification_admissions_total` | Counter | Closed `decision`: queued, silenced, unconfigured, disabled, backpressure, recursive_delivery_failure |
| `cyder_api_operations_notification_attempts_total` | Counter | Fixed `channel` webhook/smtp and `outcome` accepted/retryable/permanent_failure/unknown; only durably finished attempts |
| `cyder_api_operations_delivery_senders_active` | Gauge | Current owned sender slots, including claim/result database work and transport; maximum4 |
| `cyder_api_operations_notification_queue_pending` | Gauge | Last observed unfinished queue count including dispatching; fixed10000 limit |
| `cyder_api_operations_notification_queue_dispatching` | Gauge | Last observed persistent in-flight attempt count |
| `cyder_api_operations_notification_queue_snapshot_known` | Gauge | Starts0 (unknown);1 only after successful bounded queue read; failure restores0 while retaining old values |
| `cyder_api_operations_notification_queue_observed_timestamp_seconds` | Gauge | Timestamp of last successful queue observation; use freshness (example90s) |
| `cyder_api_operations_notification_oldest_pending_timestamp_seconds` | Gauge | Oldest unfinished job creation time; age applies only to a known fresh nonempty queue |

The existing evaluation owner publishes queue observations with its remaining read budget and existing backend owner/rollback guard. Scrapes read gauges only and never open database queries or add a task. Fixed rule/result labels contain no email, URL, User, Key or Request ID. Counter absence does not mean zero traffic or healthy upstreams. A current process reset leaves business facts and pending jobs intact.

Reference [Grafana/Prometheus assets](../deploy/observability/README.md) distinguish scrape availability from process liveness, missing data, no traffic, business/task degradation and notification faults. Their process P95 uses the existing coarse Prometheus buckets, which differ from historical versioned integer histogram bounds and low-sample/coverage semantics. Assets are static examples, validated with pinned Prometheus3.5.0; they do not deploy monitoring or certify final notification delivery.

## Ownership exclusions and follow-up

R8.2 does not expose API Key, Provider Credential, Model, Logical Model, Request ID,
names, URLs, request/response bodies, secret material, error bodies, replay,
rollup buckets, or arbitrary diagnostic context as labels or values. The exporter itself adds no Manager Metrics UI/API, delivery path, reset endpoint, dynamic configuration, database table, trace or OTLP exporter. The separate operations domain owns durable notifications, and static external alert examples live under `deploy/observability`; neither changes these exporter ownership limits.

R8.3 owns liveness/readiness and dependency criticality through `/api/health` and
`/api/ready`. A scrape never invokes either endpoint or its Database probe. The
Runtime values here remain raw component observations and must not be treated
as a universal `healthy` or `ready` result: readiness uses only an immediate
Database probe and Evidence Writer `OPEN`, not queue depth, counters, Artifact
state, Metrics reconciliation, or Redis status. R8.4 owns the remaining
Transform diagnostics operations projection and navigation work; it must not
replay persistent facts into the current-process Counters documented here.

## Current channel labels and history

Current `channel_type` labels include `DEEPSEEK` and `CLINEPASS` alongside the
eight existing channels. DeepSeek generation APIs are `chat_completions`,
`responses` and `messages`; ClinePass has `chat_completions`. They reuse the
four existing wire families and the existing bounded Provider/API series
budget. Instance generation-API disablement changes current executable
capability, while historical traffic retains its frozen API identity. Scrapes
still describe the current process only and do not replay database history or
platform routing attempts. Cost values come from internal immutable CostFacts,
not ClinePass platform-reported prices. See the
[channel guide](deepseek-clinepass.md) for local verification boundaries.
