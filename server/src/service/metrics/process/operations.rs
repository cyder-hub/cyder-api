//! Fixed-cardinality current-process observations. No persistent history replay.
use super::{
    ProcessMetrics, RecordingComponent, RecordingFailureReason, checked_counter_increment,
};
use cyder_database::operations::{AdmissionDecision, NotificationQueueObservation};
use cyder_domain::operations::{
    DeliveryOutcome, NotificationDestination, ObservationState, RuleEvaluation, RuleKind,
    RuleVerdict, SuppressionReason,
};
use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeLabelSet, EncodeMetric},
    metrics::{
        counter::Counter,
        family::Family,
        gauge::{ConstGauge, Gauge},
    },
    registry::Registry,
};
use std::{
    fmt,
    sync::{Arc, Mutex},
};

#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct RuleLabels {
    rule: &'static str,
    observation: &'static str,
    verdict: &'static str,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct AdmissionLabels {
    decision: &'static str,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct AttemptLabels {
    channel: &'static str,
    outcome: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationChannel {
    Webhook,
    Smtp,
}
impl NotificationChannel {
    pub(crate) fn from_destination(value: &NotificationDestination) -> Self {
        match value {
            NotificationDestination::Webhook {} => Self::Webhook,
            NotificationDestination::Smtp { .. } => Self::Smtp,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Webhook => "webhook",
            Self::Smtp => "smtp",
        }
    }
}
#[derive(Debug, Default)]
pub(super) struct OperationsMetrics {
    rules: Family<RuleLabels, Counter>,
    admissions: Family<AdmissionLabels, Counter>,
    attempts: Family<AttemptLabels, Counter>,
    senders_active: Gauge,
    queue: Arc<Mutex<PublishedQueue>>,
}
impl OperationsMetrics {
    pub(super) fn register(&self, registry: &mut Registry) {
        for decision in [
            "queued",
            "silenced",
            "unconfigured",
            "disabled",
            "backpressure",
            "recursive_delivery_failure",
        ] {
            self.admissions
                .get_or_create(&AdmissionLabels { decision })
                .inc_by(0);
        }
        for channel in ["webhook", "smtp"] {
            for outcome in ["accepted", "retryable", "permanent_failure", "unknown"] {
                self.attempts
                    .get_or_create(&AttemptLabels { channel, outcome })
                    .inc_by(0);
            }
        }
        registry.register(
            "operations_rule_evaluations",
            "Rule evaluations observed in this process; scopes are not labels",
            self.rules.clone(),
        );
        registry.register("operations_notification_admissions", "New durable notification admission decisions observed in this process; replay excluded", self.admissions.clone());
        registry.register("operations_notification_attempts", "Transport attempt results durably finished and observed in this process; SMTP accepted means relay acceptance", self.attempts.clone());
        registry.register(
            "operations_delivery_senders_active",
            "Owned sender slots including database work and transport I/O; fixed maximum four",
            self.senders_active.clone(),
        );
        registry.register_collector(Box::new(QueueCollector(Arc::clone(&self.queue))));
    }
}
#[derive(Clone, Copy, Debug, Default)]
struct PublishedQueue {
    value: Option<NotificationQueueObservation>,
    observed_at_ms: i64,
    known: bool,
}
#[derive(Debug)]
struct QueueCollector(Arc<Mutex<PublishedQueue>>);
impl Collector for QueueCollector {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), fmt::Error> {
        // Capture once; concurrent publication cannot mix counts/known/age.
        let snapshot = *self.0.lock().unwrap_or_else(|error| error.into_inner());
        let value = snapshot.value.unwrap_or(NotificationQueueObservation {
            queue: cyder_database::operations::NotificationQueueState::default(),
            oldest_pending_created_at_ms: None,
        });
        for (name, help, number) in [
            (
                "operations_notification_queue_pending",
                "Last observed unfinished queue count including dispatching",
                value.queue.pending,
            ),
            (
                "operations_notification_queue_dispatching",
                "Last observed persistent dispatching count",
                value.queue.dispatching,
            ),
            (
                "operations_notification_queue_snapshot_known",
                "Whether the last bounded queue observation succeeded; zero means unknown",
                i64::from(snapshot.known),
            ),
            (
                "operations_notification_queue_observed_timestamp_seconds",
                "Unix timestamp of last successful bounded queue observation",
                snapshot.observed_at_ms / 1000,
            ),
            (
                "operations_notification_oldest_pending_timestamp_seconds",
                "Oldest unfinished creation timestamp; age requires known fresh nonempty queue",
                value.oldest_pending_created_at_ms.unwrap_or(0) / 1000,
            ),
        ] {
            let metric = ConstGauge::new(number);
            let descriptor = encoder.encode_descriptor(name, help, None, metric.metric_type())?;
            metric.encode(descriptor)?;
        }
        Ok(())
    }
}
fn rule_label(rule: RuleKind) -> &'static str {
    match rule {
        RuleKind::UpstreamAvailability => "upstream_availability",
        RuleKind::UpstreamRateLimit => "upstream_rate_limit",
        RuleKind::CredentialAuthentication => "credential_authentication",
        RuleKind::SlowResponse => "slow_response",
        RuleKind::OwnerFailure => "owner_failure",
        RuleKind::PersistentBacklog => "persistent_backlog",
        RuleKind::CostCompleteness => "cost_completeness",
    }
}
impl ProcessMetrics {
    pub(crate) fn enabled_for_operations(&self) -> bool {
        self.inner.is_some()
    }
    pub(crate) fn observe_operations_rule(&self, rule: RuleKind, value: RuleEvaluation) {
        self.record_best_effort(RecordingComponent::Operations, |inner| {
            let observation = match value.observation {
                ObservationState::Fresh => "fresh",
                ObservationState::NoSamples => "no_samples",
                ObservationState::Unavailable => "unavailable",
                ObservationState::Building => "building",
            };
            let verdict = match value.verdict {
                RuleVerdict::Fault => "fault",
                RuleVerdict::Healthy => "healthy",
                RuleVerdict::Observe => "observe",
            };
            let counter = inner.operations.rules.get_or_create(&RuleLabels {
                rule: rule_label(rule),
                observation,
                verdict,
            });
            if !checked_counter_increment(&counter, 1) {
                inner.record_failure_unchecked(
                    RecordingComponent::Operations,
                    RecordingFailureReason::CounterOverflow,
                );
            }
        });
    }
    pub(crate) fn observe_operations_admission(&self, decision: &AdmissionDecision) {
        self.record_best_effort(RecordingComponent::Operations, |inner| {
            let decision = match decision {
                AdmissionDecision::Queued => "queued",
                AdmissionDecision::AlreadyRecorded => return,
                AdmissionDecision::Suppressed(reason) => match reason {
                    SuppressionReason::Silenced => "silenced",
                    SuppressionReason::Unconfigured => "unconfigured",
                    SuppressionReason::Disabled => "disabled",
                    SuppressionReason::Backpressure => "backpressure",
                    SuppressionReason::RecursiveDeliveryFailure => "recursive_delivery_failure",
                },
            };
            let counter = inner
                .operations
                .admissions
                .get_or_create(&AdmissionLabels { decision });
            if !checked_counter_increment(&counter, 1) {
                inner.record_failure_unchecked(
                    RecordingComponent::Operations,
                    RecordingFailureReason::CounterOverflow,
                );
            }
        });
    }
    pub(crate) fn observe_operations_attempt(
        &self,
        channel: NotificationChannel,
        outcome: DeliveryOutcome,
    ) {
        self.record_best_effort(RecordingComponent::Operations, |inner| {
            let outcome = match outcome {
                DeliveryOutcome::Accepted => "accepted",
                DeliveryOutcome::Retryable => "retryable",
                DeliveryOutcome::PermanentFailure => "permanent_failure",
                DeliveryOutcome::Unknown => "unknown",
            };
            let counter = inner.operations.attempts.get_or_create(&AttemptLabels {
                channel: channel.label(),
                outcome,
            });
            if !checked_counter_increment(&counter, 1) {
                inner.record_failure_unchecked(
                    RecordingComponent::Operations,
                    RecordingFailureReason::CounterOverflow,
                );
            }
        });
    }
    pub(crate) fn observe_operations_senders(&self, active: usize) {
        self.record_best_effort(RecordingComponent::Operations, |inner| {
            inner
                .operations
                .senders_active
                .set(i64::try_from(active).unwrap_or(i64::MAX));
        });
    }
    pub(crate) fn observe_operations_queue(
        &self,
        value: Option<NotificationQueueObservation>,
        at_ms: i64,
    ) {
        self.record_best_effort(RecordingComponent::Operations, |inner| {
            let mut snapshot = inner
                .operations
                .queue
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(value) = value {
                snapshot.value = Some(value);
                snapshot.observed_at_ms = at_ms;
                snapshot.known = true;
            } else {
                snapshot.known = false;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::metrics::process::PrometheusExporter;
    use cyder_database::operations::NotificationQueueState;
    #[test]
    fn operations_export_keeps_unknown_empty_and_current_process_counters_distinct() {
        let metrics = ProcessMetrics::new(true);
        let exporter = PrometheusExporter::from_process_metrics(&metrics).unwrap();
        assert!(
            exporter
                .encode()
                .unwrap()
                .contains("cyder_api_operations_notification_queue_snapshot_known 0")
        );
        metrics.observe_operations_queue(
            Some(NotificationQueueObservation {
                queue: NotificationQueueState {
                    pending: 10000,
                    dispatching: 4,
                },
                oldest_pending_created_at_ms: Some(1000),
            }),
            9000,
        );
        metrics.observe_operations_senders(4);
        metrics.observe_operations_admission(&AdmissionDecision::Suppressed(
            SuppressionReason::Backpressure,
        ));
        metrics.observe_operations_admission(&AdmissionDecision::AlreadyRecorded);
        metrics.observe_operations_attempt(NotificationChannel::Smtp, DeliveryOutcome::Accepted);
        metrics.observe_operations_attempt(NotificationChannel::Webhook, DeliveryOutcome::Unknown);
        let text = exporter.encode().unwrap();
        assert!(text.contains("cyder_api_operations_notification_queue_pending 10000"));
        assert!(text.contains("cyder_api_operations_notification_attempts_total{channel=\"smtp\",outcome=\"accepted\"} 1"));
        assert!(text.contains(
            "cyder_api_operations_notification_admissions_total{decision=\"backpressure\"} 1"
        ));
        metrics.observe_operations_queue(None, 10000);
        let text = exporter.encode().unwrap();
        assert!(text.contains("cyder_api_operations_notification_queue_snapshot_known 0"));
        assert!(text.contains("cyder_api_operations_notification_queue_pending 10000"));
        assert!(!text.contains("recipient="));
        assert!(!text.contains("request_id="));
        let fresh = PrometheusExporter::from_process_metrics(&ProcessMetrics::new(true))
            .unwrap()
            .encode()
            .unwrap();
        assert!(fresh.contains("cyder_api_operations_notification_attempts_total{channel=\"smtp\",outcome=\"accepted\"} 0"));
    }
    #[test]
    fn queue_scrape_captures_one_coherent_publication_during_concurrent_updates() {
        let metrics = ProcessMetrics::new(true);
        let exporter = PrometheusExporter::from_process_metrics(&metrics).unwrap();
        let writer = metrics.clone();
        let handle = std::thread::spawn(move || {
            for number in 2..202 {
                writer.observe_operations_queue(
                    Some(NotificationQueueObservation {
                        queue: NotificationQueueState {
                            pending: number,
                            dispatching: 0,
                        },
                        oldest_pending_created_at_ms: Some((number - 1) * 1000),
                    }),
                    number * 1000,
                );
                std::thread::yield_now();
            }
        });
        for _ in 0..200 {
            let body = exporter.encode().unwrap();
            let sample = |name: &str| -> i64 {
                body.lines()
                    .find(|line| line.starts_with(name))
                    .unwrap()
                    .split_whitespace()
                    .last()
                    .unwrap()
                    .parse()
                    .unwrap()
            };
            if sample("cyder_api_operations_notification_queue_snapshot_known ") == 1 {
                let pending = sample("cyder_api_operations_notification_queue_pending ");
                assert_eq!(
                    sample("cyder_api_operations_notification_queue_observed_timestamp_seconds "),
                    pending
                );
                assert_eq!(
                    sample("cyder_api_operations_notification_oldest_pending_timestamp_seconds "),
                    pending - 1
                );
            }
        }
        handle.join().unwrap();
    }
}
