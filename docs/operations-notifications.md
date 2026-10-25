# Operations notifications: retired in Current 30

The phase-three migration removes the entire operations notification domain:
settings and encrypted notification Secrets, seven database tables, evaluation,
events/stages, silence/resend/test commands, admissions/outbox/attempts, HTTP APIs,
frontend pages/navigation and dedicated metrics. There is no compatibility page,
disabled sender skeleton, export copy, queue recovery or automatic replay.
Historical implementations and their old acceptance reports do not describe the
current product. Do not recreate their contracts without a new explicit design.

The fixed supervised catalog now has ten tasks. Shared OperationsRead statistics,
Evidence post-commit internal notifications, runtime observations, performance
logging and non-M13 Prometheus/Grafana assets remain. See the
[architecture](backend-architecture.md), [operation results](operation-audit.md),
[Prometheus contract](prometheus-metrics.md) and
[external monitoring assets](../deploy/observability/README.md).

`server/src/service/smtp.rs` is an internal transport using the existing lettre
dependency. It accepts caller-owned connection/authentication/mail/deadline inputs
and returns safe accepted, temporary, permanent or unknown outcomes. TLS,
certificate/hostname verification, encrypted authentication, timeout and
cancellation are retained. No AppState service, supervisor owner, business
consumer, configuration page, template, recipient policy, trigger or retry owner
is added. Relay acceptance is not recipient delivery.

Run `cargo test --locked -p cyder-api --lib service::smtp::tests` for the11 local
TLS cases: SMTPS/STARTTLS, missing STARTTLS, certificate/hostname failures,
AUTH/RCPT/DATA rejection, lost confirmation, timeout/cancellation and Secret
redaction. These are controlled loopback fixtures, not external delivery.

Stop and join the old process before upgrading. Cancellation cannot retract a
remote acceptance; an old in-flight send can remain locally unknown. Current 30
does not continue any old queue. Restoring the matching old program and backup
also restores its old notification state and may send again; constrain egress
and treat unknown acceptance honestly. See the exact cleanup and matched
physical PostgreSQL/SQLite recovery procedure in the
[phase-three guide](database-refactor-phase3-upgrade.md).
