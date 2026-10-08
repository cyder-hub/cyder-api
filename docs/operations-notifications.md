# Operations events and notifications

Operations notifications use a new explicit domain, separate from the retired generic notification worker and System Config control plane. Admin owns one saved operations target set and rule configuration; admin and manager read events/deliveries and handle incidents. Ordinary Users have no management access or personal notification subscription.

## Configuration and observations

Open `/app/admin/settings/notifications` to save HTTPS Webhook and TLS SMTP settings. These are database-backed business settings, not startup YAML or environment overrides. Revision CAS prevents silent overwrite. Secrets are write-only KEEP/REPLACE/CLEAR inputs; the UI receives presence flags, clears drafts after save/failure/navigation/identity change and stores no Secret in browser persistence. Secret encryption uses the existing domain-aware startup rotation transaction.

Webhook requires HTTPS and normal certificate/hostname validation. SMTP requires SMTPS or STARTTLS, complete normal TLS validation and an independent operations sender/recipient list with at most 20 unique validated mailboxes. Settings and test commands are admin-only. Test uses the saved revision and a durable request identity; it reports admission or suppression, not completed delivery. Lost responses do not automatically repeat a command. No command accepts an arbitrary destination, body or header override.

Seven closed rules evaluate retained request/financial facts and existing runtime observations: UPSTREAM_AVAILABILITY, UPSTREAM_RATE_LIMIT, CREDENTIAL_AUTHENTICATION, SLOW_RESPONSE, OWNER_FAILURE, PERSISTENT_BACKLOG and COST_COMPLETENESS. Scopes use real Provider/Channel API/operation/response mode, upstream credential, fixed owner or closed cost-gap identities. There are 13 supervised task identities and two additional observed component identities, Database Runtime and Artifact Storage; those observations add no task. There are no scheduled model probes, automatic credential isolation or routing fallback.

Evaluation runs every 30 seconds with a shared five-second budget and fixed 500-source-page bound. Evaluation, retention cleanup and queue observations consume the same absolute deadline, including the initial active-event read. A backend that outlives the caller retains ownership until cleanup completes. FRESH, NO_SAMPLES, UNAVAILABLE and BUILDING remain distinct. Minimum samples, interval continuity, hysteresis, histogram bounds and coverage constrain trigger/recovery. Unknown, stale, absent, disabled, restarted or silenced states cannot prove recovery. Both proportional thresholds are positive and recovery remains strictly below trigger. Each terminal scan retains at most 500 dynamic scopes plus the bounded active-event page and configured rules. An ordered discovery cursor fairly continues later scopes; the active-event cursor advances only when its page is pinned into a new round. Overflow remains delayed and never proves healthy recovery.

## Event lifecycle and commands

A continuous fault merges into one ACTIVE event keyed by rule and true scope. Recovery requires fresh evidence; disabling/removing the rule closes it as CLOSED_BY_CONFIGURATION, rather than recovered. Persistent event versions, monotonic notice sequences and typed reasons preserve first/repeat/recovery/resend identity across restart.

Admin/manager can silence, unsilence and resend through the fixed event command endpoints. Silence has a fixed reason and at most 24 hours, applies to the unified target set and leaves the event lifecycle intact. Resend uses the current saved destinations and normal suppression/admission checks. It cannot override silence or supply a new destination. These commands append durable audit in the same business transaction.

Lists use stable keysets, default 50 and maximum 100. Event detail separates lifecycle, observation, commands and admissions. Delivery detail contains safe attempts/outcomes without exposing recipient addresses, destination URLs, credentials or arbitrary transport errors. See [Operations OpenAPI](openapi/manager-operations.openapi.yaml).

## Delivery and uncertainty

Durable admission, outbox and attempt transitions share native transactions and fixed global gate counts. Unfinished pending includes dispatching and is capped at 10,000; up to four sender slots include claim, transport and result persistence. A claimed job freezes its admitted destination/settings revision and evidence. A settings replacement supersedes unsent jobs while preserving already-owned work.

Each attempt has a 15-second deadline; a notification has at most five attempts and a 24-hour lifetime. Retry policy is finite, honors bounded server retry guidance and does not extend that lifetime. Restart retains the same notification identity and creates a new attempt identity after an abandoned lease is classified UNKNOWN. At least once delivery allows duplicates. UNKNOWN means acceptance could have occurred, not definitely rejected. SMTP ACCEPTED means only relay acceptance, never final recipient delivery or reading; Webhook ACCEPTED means its accepted HTTP response.

The two always-resident DEGRADABLE owners are `ops_event_evaluation` and `ops_notification_delivery`, positions 12 and 13 of the fixed catalog. Disabled/empty settings leave them running and idle. Notification failures cannot block proxy dispatch, wallet settlement or Evidence. DRAINING closes new evaluation/claims/commands, joins all owned network and database work before Database Runtime closure and shares the absolute shutdown deadline. The gateway cannot send its own outage notification after it stops; operator-owned external monitoring supplies that observation.

## Retention and monitoring

Completed attempt/job history uses 30-day retention; terminal events/stages/admissions use 90 days. ACTIVE parents, unfinished jobs/attempts and protected children remain until eligible. The existing evaluation owner deletes at most 500 physical rows per bounded step with progress and safe failure evidence. Expired test admissions without an event or outbox row share that physical-row bound. Long-lived operation audit and request/financial facts are never cleaned by this job.

[Prometheus metrics](prometheus-metrics.md) expose bounded current-process rule/admission/durable-attempt counters, sender slots and one coherent queue publication. Scrape reads only memory, never SQL. Failed reads retain the last numbers and set known=0; queue age is meaningful only with a known fresh nonempty snapshot. Process counters never replay persisted history. [Grafana/Prometheus assets](../deploy/observability/README.md) are static external examples; coarse process P95 differs from historical bounded integer quantiles. They do not deploy monitoring, promise final delivery or certify capacity.

## Verification

SQLite/PostgreSQL 17 notification repository gates cover CAS, audit atomicity, lease races, UNKNOWN retry, fixed gate counts, snapshot budgets and retention. Service gates use controlled loopback HTTPS and real TLS SMTP fixtures, strict certificate failures, four actual owners, finite retries, cancellation and result persistence. The native `pre1_operations_runtime` target combines the production router, 13 owners, a 10,000-job queue, two statistics slots/20 callers, management CAS and exact proxy wallet/Evidence. The `pre1_operations_notifications_http` target verifies current roles and safe DTOs. The ordinary-product browser `--section all` covers audit/statistics/settings/events/joint scenes and desktop/mobile identity isolation.

CI separates default finite workspace tests, explicit ignored PostgreSQL families, ordinary-product browser gates, pinned promtool checks and optional fixed 100,000 capacity checks. All million-scale data tests/verification are explicitly SKIPPED_NOT_REQUIRED and are never selected as current gates. Still-valid large checks are reused after relevant source/contract verification. Controlled fixtures and high-water process measurements do not establish vendor or global production capacity.

The delivery owner probes for due jobs/expired leases through a budgeted read before claiming. An idle queue causes no claim write transactions. A successfully persisted remote rejection remains a delivery result, while storage/lease/panic failures affect owner health. Successful processing or a healthy idle probe can restore owner health after a previous failure.
