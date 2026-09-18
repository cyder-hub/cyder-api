mod entity;
mod labels;
mod reconciliation;
mod runtime;

use std::{
    fmt,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use entity::{EntityMetrics, ProviderApiKey};
use labels::{
    CompletionLabels, CostAmountLabels, CostFactLabels, DurationLabels, EntityBudgetLabels,
    ErrorLabels, GovernanceDimensionLabels, GovernanceFailureLabels, ProtocolLabels,
    ReconciliationRecordLabels, ReconciliationTickLabels, RecordingFailureLabels, ScrapeLabels,
    TransformLabels, UsageFactLabels, UsageMeterObservationLabels, UsageQuantityLabels,
};
pub(crate) use labels::{
    EntityMetricFamily, RecordingComponent, RecordingFailureReason, ScrapeResult,
};
use prometheus_client::{
    encoding::text::encode,
    metrics::{counter::Counter, family::Family, gauge::Gauge, histogram::Histogram},
    registry::{Registry, Unit},
};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use cyder_database::runtime::DatabaseRuntime;

use super::types::MetricsWorkerTickResult;
use crate::config::PrometheusConfig;
use crate::logging::{RequestCompletionError, RequestCompletionFacts};
use cyder_domain::{
    cost::rating::CostFactDraft,
    enums::{DownstreamProtocol, RequestRecordStatus, UpstreamProtocol},
    request_evidence::{DiagnosticDetailV4, DiagnosticEventV4},
    usage::{UsageFact, UsageMeter, UsageValue},
};
use reconciliation::ReconciliationLastTick;
use runtime::RuntimeSnapshotCollector;

use crate::service::lifecycle::AppLifecycle;
use crate::service::{artifact::ArtifactWriter, request_evidence::EvidenceWriter};

pub(crate) const REQUEST_DURATION_BUCKETS_SECONDS: [f64; 14] = [
    0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0,
];

type CounterFamily<L> = Family<L, Counter>;
type GaugeFamily<L> = Family<L, Gauge>;
type DurationFamily = Family<DurationLabels, Histogram, fn() -> Histogram>;

fn request_duration_histogram() -> Histogram {
    Histogram::new(REQUEST_DURATION_BUCKETS_SECONDS.into_iter())
}

#[derive(Debug)]
struct ProcessMetricsInner {
    process_start_time_seconds: Gauge,
    prometheus_scrapes: CounterFamily<ScrapeLabels>,
    entity_budget_exceeded: GaugeFamily<EntityBudgetLabels>,
    entity_budget_overflows: CounterFamily<EntityBudgetLabels>,
    recording_failures: CounterFamily<RecordingFailureLabels>,
    entity_metrics: Arc<EntityMetrics>,
    proxy_requests_started: CounterFamily<ProtocolLabels>,
    proxy_requests_completed: CounterFamily<CompletionLabels>,
    proxy_request_errors: CounterFamily<ErrorLabels>,
    proxy_request_duration: DurationFamily,
    proxy_requests_in_flight: GaugeFamily<ProtocolLabels>,
    usage_facts: CounterFamily<UsageFactLabels>,
    usage_meter_observations: CounterFamily<UsageMeterObservationLabels>,
    usage_quantity: CounterFamily<UsageQuantityLabels>,
    cost_facts: CounterFamily<CostFactLabels>,
    cost_amount_picos: CounterFamily<CostAmountLabels>,
    governance_rejections: CounterFamily<GovernanceDimensionLabels>,
    governance_failures: CounterFamily<GovernanceFailureLabels>,
    transform_segment_outcomes: CounterFamily<TransformLabels>,
    metrics_reconciliation_ticks: CounterFamily<ReconciliationTickLabels>,
    metrics_reconciliation_records: CounterFamily<ReconciliationRecordLabels>,
    metrics_reconciliation_last_tick_timestamp: Arc<ReconciliationLastTick>,
}

impl ProcessMetricsInner {
    fn new(process_start_time_seconds: i64) -> Self {
        let entity_budget_exceeded = Family::default();
        let entity_budget_overflows = Family::default();
        let entity_metrics = Arc::new(EntityMetrics::new(
            entity_budget_exceeded.clone(),
            entity_budget_overflows.clone(),
        ));
        let inner = Self {
            process_start_time_seconds: Gauge::default(),
            prometheus_scrapes: Family::default(),
            entity_budget_exceeded,
            entity_budget_overflows,
            recording_failures: Family::default(),
            entity_metrics,
            proxy_requests_started: Family::default(),
            proxy_requests_completed: Family::default(),
            proxy_request_errors: Family::default(),
            proxy_request_duration: Family::new_with_constructor(
                request_duration_histogram as fn() -> Histogram,
            ),
            proxy_requests_in_flight: Family::default(),
            usage_facts: Family::default(),
            usage_meter_observations: Family::default(),
            usage_quantity: Family::default(),
            cost_facts: Family::default(),
            cost_amount_picos: Family::default(),
            governance_rejections: Family::default(),
            governance_failures: Family::default(),
            transform_segment_outcomes: Family::default(),
            metrics_reconciliation_ticks: Family::default(),
            metrics_reconciliation_records: Family::default(),
            metrics_reconciliation_last_tick_timestamp: Arc::new(ReconciliationLastTick::default()),
        };
        inner
            .process_start_time_seconds
            .set(process_start_time_seconds);
        for family in EntityMetricFamily::ALL {
            let labels = EntityBudgetLabels::from(family);
            inner.entity_budget_exceeded.get_or_create(&labels).set(0);
            inner
                .entity_budget_overflows
                .get_or_create(&labels)
                .inc_by(0);
        }
        inner
    }

    fn register(&self, registry: &mut Registry) {
        registry.register_with_unit(
            "process_start_time",
            "Unix timestamp when this process metrics registry was created",
            Unit::Seconds,
            self.process_start_time_seconds.clone(),
        );
        registry.register(
            "prometheus_scrapes",
            "Prometheus scrape attempts observed by result",
            self.prometheus_scrapes.clone(),
        );
        registry.register(
            "prometheus_entity_budget_exceeded",
            "Whether a provider and source metric family exhausted its process series budget",
            self.entity_budget_exceeded.clone(),
        );
        registry.register(
            "prometheus_entity_budget_overflows",
            "Provider and source metric family series-budget overflow transitions",
            self.entity_budget_overflows.clone(),
        );
        registry.register(
            "prometheus_recording_failures",
            "Best-effort process metric recording failures by fixed component and reason",
            self.recording_failures.clone(),
        );
        registry.register_collector(Box::new(Arc::clone(&self.entity_metrics)));
        registry.register(
            "proxy_requests_started",
            "Downstream proxy requests observed at the outer protocol surface",
            self.proxy_requests_started.clone(),
        );
        registry.register(
            "proxy_requests_completed",
            "Downstream proxy requests reaching their exactly-once terminal observation",
            self.proxy_requests_completed.clone(),
        );
        registry.register(
            "proxy_request_errors",
            "Terminal downstream proxy errors by fixed protocol stage and error code",
            self.proxy_request_errors.clone(),
        );
        registry.register_with_unit(
            "proxy_request_duration",
            "Full downstream proxy request lifetime",
            Unit::Seconds,
            self.proxy_request_duration.clone(),
        );
        registry.register(
            "proxy_requests_in_flight",
            "Downstream proxy requests currently in flight",
            self.proxy_requests_in_flight.clone(),
        );
        registry.register(
            "usage_facts",
            "Frozen usage facts observed by this process",
            self.usage_facts.clone(),
        );
        registry.register(
            "usage_meter_observations",
            "Frozen usage meter observations by semantic state",
            self.usage_meter_observations.clone(),
        );
        registry.register(
            "usage_quantity",
            "Known frozen usage quantities observed by this process",
            self.usage_quantity.clone(),
        );
        registry.register(
            "cost_facts",
            "Frozen cost fact drafts observed by this process",
            self.cost_facts.clone(),
        );
        registry.register_with_unit(
            "cost_amount",
            "Known frozen calculated or subtotal cost amount",
            Unit::Other("picos".to_string()),
            self.cost_amount_picos.clone(),
        );
        registry.register(
            "governance_rejections",
            "Typed governance rejections observed by this process",
            self.governance_rejections.clone(),
        );
        registry.register(
            "governance_failures",
            "Typed governance observation failures observed by this process",
            self.governance_failures.clone(),
        );
        registry.register(
            "transform_segment_outcomes",
            "Highest typed outcome for each observed transform segment",
            self.transform_segment_outcomes.clone(),
        );
        registry.register(
            "metrics_reconciliation_ticks",
            "Completed historical metrics reconciliation worker ticks by result",
            self.metrics_reconciliation_ticks.clone(),
        );
        registry.register(
            "metrics_reconciliation_records",
            "Historical metrics reconciliation records observed by outcome",
            self.metrics_reconciliation_records.clone(),
        );
        registry.register_collector(Box::new(Arc::clone(
            &self.metrics_reconciliation_last_tick_timestamp,
        )));
    }

    fn record_failure_unchecked(
        &self,
        component: RecordingComponent,
        reason: RecordingFailureReason,
    ) {
        let counter = self
            .recording_failures
            .get_or_create_owned(&RecordingFailureLabels::new(component, reason));
        let _ = checked_counter_increment(&counter, 1);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProcessMetrics {
    inner: Option<Arc<ProcessMetricsInner>>,
}

impl ProcessMetrics {
    pub(crate) fn new(enabled: bool) -> Self {
        let process_start_time_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_secs()).ok())
            .unwrap_or(0);
        Self {
            inner: enabled.then(|| Arc::new(ProcessMetricsInner::new(process_start_time_seconds))),
        }
    }

    #[cfg(test)]
    pub(crate) const fn enabled(&self) -> bool {
        self.inner.is_some()
    }

    pub(crate) fn record_scrape_result(&self, result: ScrapeResult) {
        let Some(inner) = &self.inner else {
            return;
        };
        let counter = inner
            .prometheus_scrapes
            .get_or_create_owned(&ScrapeLabels::from(result));
        if !checked_counter_increment(&counter, 1) {
            inner.record_failure_unchecked(
                RecordingComponent::Prometheus,
                RecordingFailureReason::CounterOverflow,
            );
        }
    }

    pub(crate) fn record_frozen_facts(
        &self,
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: Option<UpstreamProtocol>,
        usage_fact: Option<&UsageFact>,
        cost_fact: Option<&CostFactDraft>,
        diagnostic_events: &[DiagnosticEventV4],
    ) {
        if let Some(usage_fact) = usage_fact {
            self.record_best_effort(RecordingComponent::Usage, |inner| {
                record_usage_fact(inner, usage_fact);
            });
        }
        if let Some(cost_fact) = cost_fact {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                record_cost_fact(inner, cost_fact);
            });
        }
        self.record_best_effort(RecordingComponent::Governance, |inner| {
            for event in diagnostic_events {
                match event.detail() {
                    DiagnosticDetailV4::GovernanceRejected(detail) => increment_counter(
                        inner,
                        &inner.governance_rejections.get_or_create_owned(
                            &GovernanceDimensionLabels::from(detail.dimension),
                        ),
                        1,
                        RecordingComponent::Governance,
                    ),
                    DiagnosticDetailV4::GovernanceFailed(detail) => increment_counter(
                        inner,
                        &inner
                            .governance_failures
                            .get_or_create_owned(&GovernanceFailureLabels::from(detail.failure)),
                        1,
                        RecordingComponent::Governance,
                    ),
                    _ => {}
                }
            }
        });
        self.record_best_effort(RecordingComponent::Transform, |inner| {
            for event in diagnostic_events {
                let DiagnosticDetailV4::TransformSegmentSummarized(detail) = event.detail() else {
                    continue;
                };
                let Some(upstream_protocol) = upstream_protocol else {
                    inner.record_failure_unchecked(
                        RecordingComponent::Transform,
                        RecordingFailureReason::InternalError,
                    );
                    continue;
                };
                increment_counter(
                    inner,
                    &inner
                        .transform_segment_outcomes
                        .get_or_create_owned(&TransformLabels {
                            downstream_protocol: labels::downstream_protocol(downstream_protocol),
                            upstream_protocol: labels::upstream_protocol(upstream_protocol),
                            segment: labels::transform_segment(detail.segment),
                            outcome: labels::transform_outcome(detail.highest_outcome),
                        }),
                    1,
                    RecordingComponent::Transform,
                );
            }
        });
    }

    pub(crate) fn record_metrics_reconciliation_tick(
        &self,
        result: &MetricsWorkerTickResult,
        observed_at_ms: i64,
    ) {
        self.record_best_effort(RecordingComponent::MetricsReconciliation, |inner| {
            let tick_result = if result.failed == 0 {
                "success"
            } else {
                "degraded"
            };
            increment_counter(
                inner,
                &inner.metrics_reconciliation_ticks.get_or_create_owned(
                    &ReconciliationTickLabels {
                        result: tick_result,
                    },
                ),
                1,
                RecordingComponent::MetricsReconciliation,
            );
            for (outcome, value) in [
                ("processed", result.processed),
                ("skipped", result.skipped),
                ("failed", result.failed),
            ] {
                if value == 0 {
                    continue;
                }
                increment_counter(
                    inner,
                    &inner
                        .metrics_reconciliation_records
                        .get_or_create_owned(&ReconciliationRecordLabels { outcome }),
                    value,
                    RecordingComponent::MetricsReconciliation,
                );
            }
            if !inner
                .metrics_reconciliation_last_tick_timestamp
                .set_milliseconds(observed_at_ms)
            {
                inner.record_failure_unchecked(
                    RecordingComponent::MetricsReconciliation,
                    RecordingFailureReason::InternalError,
                );
            }
        });
    }

    fn record_best_effort(
        &self,
        component: RecordingComponent,
        record: impl FnOnce(&ProcessMetricsInner),
    ) {
        let Some(inner) = &self.inner else {
            return;
        };
        if catch_unwind(AssertUnwindSafe(|| record(inner))).is_err() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                inner.record_failure_unchecked(component, RecordingFailureReason::InternalError);
            }));
        }
    }

    pub(crate) fn record_proxy_started(&self, downstream_protocol: DownstreamProtocol) {
        let Some(inner) = &self.inner else {
            return;
        };
        let labels = ProtocolLabels::from(downstream_protocol);
        let started = inner.proxy_requests_started.get_or_create_owned(&labels);
        if !checked_counter_increment(&started, 1) {
            inner.record_failure_unchecked(
                RecordingComponent::Proxy,
                RecordingFailureReason::CounterOverflow,
            );
        }
        let in_flight = inner.proxy_requests_in_flight.get_or_create_owned(&labels);
        if !checked_gauge_add(&in_flight, 1) {
            inner.record_failure_unchecked(
                RecordingComponent::Proxy,
                RecordingFailureReason::CounterOverflow,
            );
        }
    }

    pub(crate) fn record_proxy_completion(
        &self,
        facts: &RequestCompletionFacts,
        provider_api: Option<(i64, cyder_domain::channel::ChannelApiIdentity)>,
    ) {
        let Some(inner) = &self.inner else {
            return;
        };
        let operation = labels::operation(facts.operation);
        let status = labels::request_status(facts.request_status);
        let completed = inner
            .proxy_requests_completed
            .get_or_create_owned(&CompletionLabels {
                downstream_protocol: labels::downstream_protocol(facts.downstream_protocol),
                operation,
                status,
                stage: labels::execution_stage(facts.stage),
            });
        if !checked_counter_increment(&completed, 1) {
            inner.record_failure_unchecked(
                RecordingComponent::Proxy,
                RecordingFailureReason::CounterOverflow,
            );
        }

        if facts.request_status == RequestRecordStatus::Error {
            let errors = inner
                .proxy_request_errors
                .get_or_create_owned(&ErrorLabels {
                    downstream_protocol: labels::downstream_protocol(facts.downstream_protocol),
                    stage: labels::execution_stage(facts.stage),
                    error_code: completion_error_code(facts.error_code),
                });
            if !checked_counter_increment(&errors, 1) {
                inner.record_failure_unchecked(
                    RecordingComponent::Proxy,
                    RecordingFailureReason::CounterOverflow,
                );
            }
        }

        inner
            .proxy_request_duration
            .get_or_create(&DurationLabels {
                downstream_protocol: labels::downstream_protocol(facts.downstream_protocol),
                operation,
                status,
            })
            .observe(facts.duration_ms.max(0) as f64 / 1_000.0);

        if let Some((provider_id, channel_api)) = provider_api {
            let Some(key) = ProviderApiKey::try_new(provider_id, channel_api) else {
                inner.record_failure_unchecked(
                    RecordingComponent::ProviderApi,
                    RecordingFailureReason::InternalError,
                );
                return;
            };
            inner.entity_metrics.record_completion(key, facts);
        }
    }

    pub(crate) fn release_proxy_in_flight(&self, downstream_protocol: DownstreamProtocol) {
        let Some(inner) = &self.inner else {
            return;
        };
        let gauge = inner
            .proxy_requests_in_flight
            .get_or_create_owned(&ProtocolLabels::from(downstream_protocol));
        if !checked_gauge_add(&gauge, -1) {
            inner.record_failure_unchecked(
                RecordingComponent::Proxy,
                RecordingFailureReason::InternalError,
            );
        }
    }

    pub(crate) fn record_failure(
        &self,
        component: RecordingComponent,
        reason: RecordingFailureReason,
    ) {
        if let Some(inner) = &self.inner {
            inner.record_failure_unchecked(component, reason);
        }
    }

    #[cfg(test)]
    fn encode_for_test(&self) -> String {
        match PrometheusExporter::from_process_metrics(self) {
            Some(exporter) => exporter.encode().expect("test exposition should encode"),
            None => "# EOF\n".to_string(),
        }
    }

    #[cfg(test)]
    fn set_scrape_counter_for_test(&self, result: ScrapeResult, value: u64) {
        let inner = self.inner.as_ref().expect("metrics should be enabled");
        let counter = inner
            .prometheus_scrapes
            .get_or_create_owned(&ScrapeLabels::from(result));
        counter.inner().store(value, Ordering::Relaxed);
    }
}

fn record_usage_fact(inner: &ProcessMetricsInner, fact: &UsageFact) {
    let billability = labels::usage_billability(fact.billability());
    increment_counter(
        inner,
        &inner.usage_facts.get_or_create_owned(&UsageFactLabels {
            billability,
            completeness: labels::usage_completeness(fact.completeness()),
            finality: labels::usage_finality(fact.finality()),
        }),
        1,
        RecordingComponent::Usage,
    );
    for meter in UsageMeter::ALL {
        let value = fact.meters().get(meter);
        increment_counter(
            inner,
            &inner
                .usage_meter_observations
                .get_or_create_owned(&UsageMeterObservationLabels {
                    meter: labels::usage_meter(meter),
                    billability,
                    state: labels::usage_observation_state(value),
                }),
            1,
            RecordingComponent::Usage,
        );
        let UsageValue::Known { quantity, source } = value else {
            continue;
        };
        let Some(source) = labels::usage_quantity_source(source) else {
            inner.record_failure_unchecked(
                RecordingComponent::Usage,
                RecordingFailureReason::InternalError,
            );
            continue;
        };
        let Ok(quantity) = u64::try_from(quantity.get()) else {
            inner.record_failure_unchecked(
                RecordingComponent::Usage,
                RecordingFailureReason::InternalError,
            );
            continue;
        };
        increment_counter(
            inner,
            &inner
                .usage_quantity
                .get_or_create_owned(&UsageQuantityLabels {
                    meter: labels::usage_meter(meter),
                    billability,
                    source,
                }),
            quantity,
            RecordingComponent::Usage,
        );
    }
}

fn record_cost_fact(inner: &ProcessMetricsInner, fact: &CostFactDraft) {
    increment_counter(
        inner,
        &inner.cost_facts.get_or_create_owned(&CostFactLabels {
            billing_mode: labels::billing_mode(fact.billing_mode()),
            rating_status: labels::rating_status(fact.status()),
        }),
        1,
        RecordingComponent::Cost,
    );
    let amount = fact
        .calculated()
        .map(|amount| (amount, "calculated"))
        .or_else(|| {
            fact.known_subtotal()
                .map(|amount| (amount, "known_subtotal"))
        });
    let Some((amount, amount_kind)) = amount else {
        return;
    };
    let Ok(amount_picos) = u64::try_from(amount.amount_picos) else {
        inner.record_failure_unchecked(
            RecordingComponent::Cost,
            RecordingFailureReason::InternalError,
        );
        return;
    };
    increment_counter(
        inner,
        &inner
            .cost_amount_picos
            .get_or_create_owned(&CostAmountLabels {
                currency: amount.currency.as_str().to_string(),
                amount_kind,
            }),
        amount_picos,
        RecordingComponent::Cost,
    );
}

fn increment_counter(
    inner: &ProcessMetricsInner,
    counter: &Counter,
    amount: u64,
    component: RecordingComponent,
) {
    if !checked_counter_increment(counter, amount) {
        inner.record_failure_unchecked(component, RecordingFailureReason::CounterOverflow);
    }
}

const PROMETHEUS_ENCODE_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) trait PrometheusEncoder: fmt::Debug + Send + Sync {
    fn encode(&self) -> Result<String, fmt::Error>;
}

struct RegistryEncoder {
    registry: Registry,
}

impl fmt::Debug for RegistryEncoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RegistryEncoder")
            .field("registry", &"<per-app-state>")
            .finish()
    }
}

impl PrometheusEncoder for RegistryEncoder {
    fn encode(&self) -> Result<String, fmt::Error> {
        let mut body = String::new();
        encode(&mut body, &self.registry)?;
        Ok(body)
    }
}

#[derive(Clone)]
struct PrometheusSecretVerifier {
    expected_digest: [u8; 32],
}

impl PrometheusSecretVerifier {
    fn new(secret: &str) -> Self {
        Self {
            expected_digest: Sha256::digest(secret.as_bytes()).into(),
        }
    }

    fn verify(&self, candidate: &str) -> bool {
        let candidate_digest: [u8; 32] = Sha256::digest(candidate.as_bytes()).into();
        bool::from(self.expected_digest.ct_eq(&candidate_digest))
    }
}

impl fmt::Debug for PrometheusSecretVerifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PrometheusSecretVerifier(<redacted>)")
    }
}

pub(crate) struct PrometheusExporter {
    encoder: Arc<dyn PrometheusEncoder>,
    process_metrics: ProcessMetrics,
    permit: Arc<Semaphore>,
    verifier: Option<PrometheusSecretVerifier>,
    encode_timeout: Duration,
    anonymous_warning_logged: AtomicBool,
}

impl fmt::Debug for PrometheusExporter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PrometheusExporter")
            .field("encoder", &self.encoder)
            .field("permit", &"<single encode slot>")
            .field("verifier", &self.verifier)
            .field("encode_timeout", &self.encode_timeout)
            .field(
                "anonymous_warning_logged",
                &self.anonymous_warning_logged.load(Ordering::Relaxed),
            )
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PrometheusEncodeFailure {
    Overloaded,
    Timeout,
    EncodeError,
}

impl PrometheusExporter {
    #[cfg(test)]
    pub(crate) fn from_process_metrics(process_metrics: &ProcessMetrics) -> Option<Self> {
        let inner = process_metrics.inner.as_ref()?;
        let mut registry = Registry::with_prefix("cyder_api");
        inner.register(&mut registry);
        Some(Self::new(
            process_metrics.clone(),
            Arc::new(RegistryEncoder { registry }),
            None,
            PROMETHEUS_ENCODE_TIMEOUT,
        ))
    }

    pub(crate) fn from_process_metrics_and_runtime(
        process_metrics: &ProcessMetrics,
        evidence_writer: Arc<EvidenceWriter>,
        artifact_writer: Arc<ArtifactWriter>,
        database: Arc<DatabaseRuntime>,
        lifecycle: Arc<AppLifecycle>,
        config: &PrometheusConfig,
    ) -> Option<Self> {
        let inner = process_metrics.inner.as_ref()?;
        let mut registry = Registry::with_prefix("cyder_api");
        inner.register(&mut registry);
        registry.register_collector(Box::new(RuntimeSnapshotCollector::new(
            evidence_writer,
            artifact_writer,
            database,
            lifecycle,
        )));
        Some(Self::new(
            process_metrics.clone(),
            Arc::new(RegistryEncoder { registry }),
            config
                .secret
                .as_ref()
                .map(|secret| PrometheusSecretVerifier::new(secret.expose())),
            PROMETHEUS_ENCODE_TIMEOUT,
        ))
    }

    #[cfg(test)]
    pub(crate) fn encode(&self) -> Result<String, fmt::Error> {
        self.encoder.encode()
    }

    fn new(
        process_metrics: ProcessMetrics,
        encoder: Arc<dyn PrometheusEncoder>,
        verifier: Option<PrometheusSecretVerifier>,
        encode_timeout: Duration,
    ) -> Self {
        Self {
            encoder,
            process_metrics,
            permit: Arc::new(Semaphore::new(1)),
            verifier,
            encode_timeout,
            anonymous_warning_logged: AtomicBool::new(false),
        }
    }

    pub(crate) fn requires_authorization(&self) -> bool {
        self.verifier.is_some()
    }

    pub(crate) fn authorize_bearer(&self, candidate: &str) -> bool {
        self.verifier
            .as_ref()
            .is_none_or(|verifier| verifier.verify(candidate))
    }

    pub(crate) fn record_unauthorized(&self) {
        self.process_metrics
            .record_scrape_result(ScrapeResult::Unauthorized);
    }

    pub(crate) fn log_anonymous_access_warning(&self, target_addr: &str) -> bool {
        if self.verifier.is_some()
            || self
                .anonymous_warning_logged
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return false;
        }
        crate::warn_event!(
            "startup.prometheus_anonymous_access_enabled",
            target_addr = target_addr,
            path = "/metrics",
        );
        true
    }

    pub(crate) async fn encode_with_limits(
        self: &Arc<Self>,
    ) -> Result<String, PrometheusEncodeFailure> {
        let permit = Arc::clone(&self.permit).try_acquire_owned().map_err(|_| {
            self.process_metrics
                .record_scrape_result(ScrapeResult::Overloaded);
            PrometheusEncodeFailure::Overloaded
        })?;
        let encoder = Arc::clone(&self.encoder);
        let task = tokio::task::spawn_blocking(move || encode_holding_permit(encoder, permit));
        match tokio::time::timeout(self.encode_timeout, task).await {
            Err(_) => {
                self.process_metrics
                    .record_scrape_result(ScrapeResult::Timeout);
                Err(PrometheusEncodeFailure::Timeout)
            }
            Ok(Ok(Ok(body))) => {
                self.process_metrics
                    .record_scrape_result(ScrapeResult::Success);
                Ok(body)
            }
            Ok(Ok(Err(())) | Err(_)) => {
                self.process_metrics
                    .record_scrape_result(ScrapeResult::EncodeError);
                Err(PrometheusEncodeFailure::EncodeError)
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn from_test_encoder(
        process_metrics: &ProcessMetrics,
        secret: Option<&str>,
        encoder: Arc<dyn PrometheusEncoder>,
        encode_timeout: Duration,
    ) -> Self {
        Self::new(
            process_metrics.clone(),
            encoder,
            secret.map(PrometheusSecretVerifier::new),
            encode_timeout,
        )
    }

    #[cfg(test)]
    pub(crate) fn available_encode_permits(&self) -> usize {
        self.permit.available_permits()
    }
}

fn encode_holding_permit(
    encoder: Arc<dyn PrometheusEncoder>,
    permit: OwnedSemaphorePermit,
) -> Result<String, ()> {
    let _permit = permit;
    catch_unwind(AssertUnwindSafe(|| encoder.encode()))
        .map_err(|_| ())?
        .map_err(|_| ())
}

fn checked_counter_increment(counter: &Counter, amount: u64) -> bool {
    let atomic = counter.inner();
    let mut current = atomic.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(amount) else {
            return false;
        };
        match atomic.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

fn checked_gauge_add(gauge: &Gauge, amount: i64) -> bool {
    let atomic = gauge.inner();
    let mut current = atomic.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(amount) else {
            return false;
        };
        if next < 0 {
            return false;
        }
        match atomic.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}

const fn completion_error_code(error: Option<RequestCompletionError>) -> &'static str {
    match error {
        Some(error) => error.as_str(),
        None => "unclassified",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity,
            ChannelType, FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
        },
        cost::{
            rate_card::CurrencyCode,
            rating::{
                CostFactIssue, MoneyPicos, RatingContextSnapshot, RatingContextState,
                RatingFingerprint, RatingIssueCode, RatingStatus,
            },
        },
        enums::{BillingMode, CostNonBillableReason, ExecutionStage},
        request_evidence::{
            DiagnosticCollectorV4, GovernanceDimensionV1, GovernanceFailedDetailV1,
            GovernanceFailureKindV1, GovernanceRejectedDetailV1, RequestRecordId,
            TransformOutcomeKind, TransformSegmentSummaryDetailV3, TransformSegmentV3,
        },
        usage::{UsageEvidenceSource, UsageFinality, UsageObservation, UsageProducerProfile},
    };

    fn frozen_channel_api() -> FrozenChannelApiIdentity {
        FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 2,
            model_id: 3,
            model_version_id: 4,
            api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::ChatCompletions,
            },
            request_contract: ApiRequestContractId::ChatCompletions,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .expect("metrics fixture channel API should be valid")
    }

    fn sample_label_keys(body: &str, metric_name: &str) -> BTreeSet<String> {
        let line = body
            .lines()
            .find(|line| {
                line.starts_with(metric_name)
                    && line
                        .as_bytes()
                        .get(metric_name.len())
                        .is_some_and(|byte| matches!(byte, b'{' | b' '))
            })
            .unwrap_or_else(|| panic!("missing sample {metric_name} in:\n{body}"));
        let Some((_, labels_and_value)) = line.split_once('{') else {
            return BTreeSet::new();
        };
        let (labels, _) = labels_and_value
            .split_once('}')
            .expect("labeled sample should close its label set");
        labels
            .split(',')
            .map(|label| {
                label
                    .split_once('=')
                    .expect("label should contain equals")
                    .0
                    .to_string()
            })
            .collect()
    }

    fn observe_every_fixed_family(metrics: &ProcessMetrics) {
        let inner = metrics.inner.as_ref().expect("metrics should be enabled");
        inner
            .prometheus_scrapes
            .get_or_create(&ScrapeLabels { result: "success" })
            .inc();
        inner
            .recording_failures
            .get_or_create(&RecordingFailureLabels {
                component: "prometheus",
                reason: "internal_error",
            })
            .inc();
        inner
            .proxy_requests_started
            .get_or_create(&ProtocolLabels {
                downstream_protocol: "openai",
            })
            .inc();
        inner
            .proxy_requests_completed
            .get_or_create(&CompletionLabels {
                downstream_protocol: "openai",
                operation: "generation",
                status: "success",
                stage: "downstream_send",
            })
            .inc();
        inner
            .proxy_request_errors
            .get_or_create(&ErrorLabels {
                downstream_protocol: "openai",
                stage: "parse",
                error_code: "invalid_request_error",
            })
            .inc();
        inner
            .proxy_request_duration
            .get_or_create(&DurationLabels {
                downstream_protocol: "openai",
                operation: "generation",
                status: "success",
            })
            .observe(0.25);
        inner
            .proxy_requests_in_flight
            .get_or_create(&ProtocolLabels {
                downstream_protocol: "openai",
            })
            .set(1);
        inner
            .usage_facts
            .get_or_create(&UsageFactLabels {
                billability: "billable",
                completeness: "complete",
                finality: "final",
            })
            .inc();
        inner
            .usage_meter_observations
            .get_or_create(&UsageMeterObservationLabels {
                meter: "request.count",
                billability: "billable",
                state: "known_provider_reported",
            })
            .inc();
        inner
            .usage_quantity
            .get_or_create(&UsageQuantityLabels {
                meter: "request.count",
                billability: "billable",
                source: "provider_reported",
            })
            .inc();
        inner
            .cost_facts
            .get_or_create(&CostFactLabels {
                billing_mode: "metered",
                rating_status: "rated",
            })
            .inc();
        inner
            .cost_amount_picos
            .get_or_create(&CostAmountLabels {
                currency: "USD".to_string(),
                amount_kind: "calculated",
            })
            .inc();
        inner
            .governance_rejections
            .get_or_create(&GovernanceDimensionLabels { dimension: "rpm" })
            .inc();
        inner
            .governance_failures
            .get_or_create(&GovernanceFailureLabels {
                failure: "runtime_state_unavailable",
            })
            .inc();
        inner
            .transform_segment_outcomes
            .get_or_create(&TransformLabels {
                downstream_protocol: "openai",
                upstream_protocol: "anthropic",
                segment: "request",
                outcome: "lossless",
            })
            .inc();
        metrics.record_metrics_reconciliation_tick(
            &MetricsWorkerTickResult {
                processed: 1,
                skipped: 0,
                failed: 0,
            },
            1_250,
        );
    }

    #[test]
    fn disabled_process_metrics_are_a_side_effect_free_noop() {
        let metrics = ProcessMetrics::new(false);
        metrics.record_scrape_result(ScrapeResult::Success);
        metrics.record_failure(
            RecordingComponent::Proxy,
            RecordingFailureReason::InternalError,
        );
        metrics.record_metrics_reconciliation_tick(
            &MetricsWorkerTickResult {
                processed: 1,
                skipped: 1,
                failed: 1,
            },
            1_000,
        );

        assert!(!metrics.enabled());
        assert!(PrometheusExporter::from_process_metrics(&metrics).is_none());
        assert_eq!(metrics.encode_for_test(), "# EOF\n");
    }

    #[test]
    fn enabled_registry_uses_openmetrics_prefix_schema_and_real_initial_samples_only() {
        let metrics = ProcessMetrics::new(true);
        let initial_body = metrics.encode_for_test();

        assert!(initial_body.ends_with("# EOF\n"));
        assert!(initial_body.contains("# TYPE cyder_api_process_start_time_seconds gauge\n"));
        assert!(initial_body.contains("# UNIT cyder_api_process_start_time_seconds seconds\n"));
        for forbidden_sample in [
            "cyder_api_proxy_requests_started_total{",
            "cyder_api_usage_facts_total{",
            "cyder_api_cost_facts_total{",
            "cyder_api_transform_segment_outcomes_total{",
            "cyder_api_metrics_reconciliation_ticks_total{",
            "cyder_api_metrics_reconciliation_records_total{",
            "cyder_api_metrics_reconciliation_last_tick_timestamp_seconds ",
        ] {
            assert!(!initial_body.contains(forbidden_sample));
        }
        assert_eq!(
            initial_body
                .matches("cyder_api_prometheus_entity_budget_exceeded{")
                .count(),
            3
        );
        assert_eq!(
            initial_body
                .matches("cyder_api_prometheus_entity_budget_overflows_total{")
                .count(),
            3
        );

        observe_every_fixed_family(&metrics);
        let body = metrics.encode_for_test();
        let expected_types = [
            ("process_start_time_seconds", "gauge"),
            ("prometheus_scrapes", "counter"),
            ("prometheus_entity_budget_exceeded", "gauge"),
            ("prometheus_entity_budget_overflows", "counter"),
            ("prometheus_recording_failures", "counter"),
            ("proxy_requests_started", "counter"),
            ("proxy_requests_completed", "counter"),
            ("proxy_request_errors", "counter"),
            ("proxy_request_duration_seconds", "histogram"),
            ("proxy_requests_in_flight", "gauge"),
            ("usage_facts", "counter"),
            ("usage_meter_observations", "counter"),
            ("usage_quantity", "counter"),
            ("cost_facts", "counter"),
            ("cost_amount_picos", "counter"),
            ("governance_rejections", "counter"),
            ("governance_failures", "counter"),
            ("transform_segment_outcomes", "counter"),
            ("metrics_reconciliation_ticks", "counter"),
            ("metrics_reconciliation_records", "counter"),
            (
                "metrics_reconciliation_last_tick_timestamp_seconds",
                "gauge",
            ),
        ];
        for (name, metric_type) in expected_types {
            assert!(
                body.contains(&format!("# HELP cyder_api_{name} ")),
                "missing HELP for {name}:\n{body}"
            );
            assert!(
                body.contains(&format!("# TYPE cyder_api_{name} {metric_type}\n")),
                "missing TYPE for {name}:\n{body}"
            );
        }
        let expected_labels: [(&str, &[&str]); 20] = [
            ("cyder_api_prometheus_scrapes_total", &["result"]),
            ("cyder_api_prometheus_entity_budget_exceeded", &["family"]),
            (
                "cyder_api_prometheus_entity_budget_overflows_total",
                &["family"],
            ),
            (
                "cyder_api_prometheus_recording_failures_total",
                &["component", "reason"],
            ),
            (
                "cyder_api_proxy_requests_started_total",
                &["downstream_protocol"],
            ),
            (
                "cyder_api_proxy_requests_completed_total",
                &["downstream_protocol", "operation", "stage", "status"],
            ),
            (
                "cyder_api_proxy_request_errors_total",
                &["downstream_protocol", "error_code", "stage"],
            ),
            (
                "cyder_api_proxy_request_duration_seconds_sum",
                &["downstream_protocol", "operation", "status"],
            ),
            (
                "cyder_api_proxy_requests_in_flight",
                &["downstream_protocol"],
            ),
            (
                "cyder_api_usage_facts_total",
                &["billability", "completeness", "finality"],
            ),
            (
                "cyder_api_usage_meter_observations_total",
                &["billability", "meter", "state"],
            ),
            (
                "cyder_api_usage_quantity_total",
                &["billability", "meter", "source"],
            ),
            (
                "cyder_api_cost_facts_total",
                &["billing_mode", "rating_status"],
            ),
            (
                "cyder_api_cost_amount_picos_total",
                &["amount_kind", "currency"],
            ),
            ("cyder_api_governance_rejections_total", &["dimension"]),
            ("cyder_api_governance_failures_total", &["failure"]),
            (
                "cyder_api_transform_segment_outcomes_total",
                &[
                    "downstream_protocol",
                    "outcome",
                    "segment",
                    "upstream_protocol",
                ],
            ),
            ("cyder_api_metrics_reconciliation_ticks_total", &["result"]),
            (
                "cyder_api_metrics_reconciliation_records_total",
                &["outcome"],
            ),
            (
                "cyder_api_metrics_reconciliation_last_tick_timestamp_seconds",
                &[],
            ),
        ];
        for (metric_name, label_keys) in expected_labels {
            assert_eq!(
                sample_label_keys(&body, metric_name),
                label_keys
                    .iter()
                    .map(|key| (*key).to_string())
                    .collect::<BTreeSet<_>>(),
                "unexpected labels for {metric_name}"
            );
        }
        assert!(body.contains("# UNIT cyder_api_proxy_request_duration_seconds seconds\n"));
        assert!(body.contains("# UNIT cyder_api_cost_amount_picos picos\n"));
        assert!(body.contains(
            "# UNIT cyder_api_metrics_reconciliation_last_tick_timestamp_seconds seconds\n"
        ));
        for line in body.lines().filter(|line| line.starts_with("# HELP ")) {
            let mut fields = line.splitn(4, ' ');
            assert_eq!(fields.next(), Some("#"));
            assert_eq!(fields.next(), Some("HELP"));
            assert!(
                fields
                    .next()
                    .is_some_and(|name| name.starts_with("cyder_api_"))
            );
            assert!(fields.next().is_some_and(|help| !help.trim().is_empty()));
        }
        assert_eq!(
            body.lines()
                .filter(|line| line.starts_with("# HELP "))
                .count(),
            21
        );
        assert!(!body.contains("_created"));
        assert_eq!(body.matches("# EOF\n").count(), 1);
    }

    #[test]
    fn reconciliation_ticks_preserve_outcome_zero_and_latest_timestamp_semantics() {
        let metrics = ProcessMetrics::new(true);
        let initial_body = metrics.encode_for_test();
        for absent in [
            "cyder_api_metrics_reconciliation_ticks_total{",
            "cyder_api_metrics_reconciliation_records_total{",
            "cyder_api_metrics_reconciliation_last_tick_timestamp_seconds ",
        ] {
            assert!(!initial_body.contains(absent));
        }

        metrics.record_metrics_reconciliation_tick(&MetricsWorkerTickResult::default(), 1_250);
        let zero_work_body = metrics.encode_for_test();
        assert!(
            zero_work_body
                .contains("cyder_api_metrics_reconciliation_ticks_total{result=\"success\"} 1")
        );
        assert!(!zero_work_body.contains("cyder_api_metrics_reconciliation_records_total{"));
        assert!(
            zero_work_body
                .contains("cyder_api_metrics_reconciliation_last_tick_timestamp_seconds 1.25")
        );

        metrics.record_metrics_reconciliation_tick(
            &MetricsWorkerTickResult {
                processed: 3,
                skipped: 2,
                failed: 1,
            },
            2_500,
        );
        let degraded_body = metrics.encode_for_test();
        for expected in [
            "cyder_api_metrics_reconciliation_ticks_total{result=\"success\"} 1",
            "cyder_api_metrics_reconciliation_ticks_total{result=\"degraded\"} 1",
            "cyder_api_metrics_reconciliation_records_total{outcome=\"processed\"} 3",
            "cyder_api_metrics_reconciliation_records_total{outcome=\"skipped\"} 2",
            "cyder_api_metrics_reconciliation_records_total{outcome=\"failed\"} 1",
            "cyder_api_metrics_reconciliation_last_tick_timestamp_seconds 2.5",
        ] {
            assert!(degraded_body.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn checked_counter_overflow_does_not_wrap_or_panic() {
        let metrics = ProcessMetrics::new(true);
        metrics.set_scrape_counter_for_test(ScrapeResult::Success, u64::MAX);

        metrics.record_scrape_result(ScrapeResult::Success);
        let body = metrics.encode_for_test();

        assert!(body.contains(
            "cyder_api_prometheus_scrapes_total{result=\"success\"} 18446744073709551615"
        ));
        assert!(body.contains(
            "cyder_api_prometheus_recording_failures_total{component=\"prometheus\",reason=\"counter_overflow\"} 1"
        ));
    }

    #[test]
    fn registries_are_isolated_between_process_metrics_instances() {
        let first = ProcessMetrics::new(true);
        let second = ProcessMetrics::new(true);
        first.record_scrape_result(ScrapeResult::Success);

        assert!(
            first
                .encode_for_test()
                .contains("cyder_api_prometheus_scrapes_total{result=\"success\"} 1")
        );
        assert!(
            !second
                .encode_for_test()
                .contains("cyder_api_prometheus_scrapes_total{result=\"success\"}")
        );
    }

    fn cost_issue() -> CostFactIssue {
        CostFactIssue::try_new(
            0,
            RatingIssueCode::MissingUsage,
            Some(UsageMeter::TokenOutput),
            None,
            None,
            None,
            None,
        )
        .expect("cost issue should be valid")
    }

    fn metered_cost_fact(status: RatingStatus) -> CostFactDraft {
        let context = RatingContextSnapshot::try_new(
            2_000,
            frozen_channel_api(),
            None,
            None,
            None,
            RatingContextState::MissingBinding,
        )
        .expect("missing-binding context should be valid");
        let money = |amount| {
            MoneyPicos::try_new(
                CurrencyCode::parse("USD").expect("USD should be active"),
                amount,
            )
            .expect("non-negative money should be valid")
        };
        let (context, calculated, known_subtotal, issues) = match status {
            RatingStatus::Rated => (Some(context), Some(money(0)), None, vec![]),
            RatingStatus::PartiallyRated => {
                (Some(context), None, Some(money(11)), vec![cost_issue()])
            }
            RatingStatus::Unrated => (Some(context), None, None, vec![cost_issue()]),
            RatingStatus::RatingFailed => (Some(context), None, Some(money(5)), vec![cost_issue()]),
            RatingStatus::NotBillable => (None, None, None, vec![]),
        };
        CostFactDraft::try_new(
            status,
            context,
            calculated,
            known_subtotal,
            vec![],
            issues,
            RatingFingerprint::from_bytes([0; 32]),
        )
        .expect("cost fact fixture should be valid")
    }

    fn free_cost_fact() -> CostFactDraft {
        CostFactDraft::try_new_with_billing(
            BillingMode::Free,
            Some(CostNonBillableReason::ModelFree),
            RatingStatus::NotBillable,
            None,
            None,
            None,
            vec![],
            vec![],
            RatingFingerprint::from_bytes([1; 32]),
        )
        .expect("free cost fact should be valid")
    }

    fn governance_event(rejected: bool) -> Vec<DiagnosticEventV4> {
        let mut collector = DiagnosticCollectorV4::new(
            RequestRecordId::parse(if rejected {
                "2b2a890d-fc28-4fe2-9898-0050b4cd7271"
            } else {
                "74621328-cbab-48ab-a32a-054f928c3ac4"
            })
            .expect("request id should parse"),
        );
        let detail = if rejected {
            DiagnosticDetailV4::GovernanceRejected(GovernanceRejectedDetailV1 {
                dimension: GovernanceDimensionV1::DailyTokens,
                limit: 10,
                observed: 11,
                retry_after_ms: None,
            })
        } else {
            DiagnosticDetailV4::GovernanceFailed(GovernanceFailedDetailV1 {
                failure: GovernanceFailureKindV1::RuntimeStateUnavailable,
            })
        };
        collector
            .try_record(ExecutionStage::Governance, 1, detail)
            .expect("governance detail should record");
        collector.into_events()
    }

    fn transform_event(
        request_id: &str,
        segment: TransformSegmentV3,
        outcome: TransformOutcomeKind,
    ) -> Vec<DiagnosticEventV4> {
        let count = |candidate| u64::from(candidate == outcome);
        let mut collector = DiagnosticCollectorV4::new(
            RequestRecordId::parse(request_id).expect("request id should parse"),
        );
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                1,
                segment,
                vec![DiagnosticDetailV4::TransformSegmentSummarized(
                    TransformSegmentSummaryDetailV3 {
                        segment,
                        total_fact_count: 1,
                        internal_retained_count: 1,
                        internal_dropped_count: 0,
                        issue_group_retained_count: 0,
                        omitted_fatal_issue_fact_count: count(TransformOutcomeKind::FatalError),
                        omitted_reject_issue_fact_count: count(
                            TransformOutcomeKind::ExplicitReject,
                        ),
                        omitted_major_loss_issue_fact_count: count(
                            TransformOutcomeKind::ControlledLossMajor,
                        ),
                        omitted_observation_degraded_issue_fact_count: count(
                            TransformOutcomeKind::ObservationDegraded,
                        ),
                        omitted_minor_loss_issue_fact_count: count(
                            TransformOutcomeKind::ControlledLossMinor,
                        ),
                        passthrough_count: count(TransformOutcomeKind::Passthrough),
                        lossless_count: count(TransformOutcomeKind::Lossless),
                        controlled_loss_minor_count: count(
                            TransformOutcomeKind::ControlledLossMinor,
                        ),
                        controlled_loss_major_count: count(
                            TransformOutcomeKind::ControlledLossMajor,
                        ),
                        explicit_reject_count: count(TransformOutcomeKind::ExplicitReject),
                        fatal_error_count: count(TransformOutcomeKind::FatalError),
                        observation_degraded_count: count(
                            TransformOutcomeKind::ObservationDegraded,
                        ),
                        highest_outcome: outcome,
                    },
                )],
            )
            .expect("transform segment should record");
        collector.into_events()
    }

    #[test]
    fn frozen_fact_recorder_preserves_typed_states_zero_values_and_absence() {
        let metrics = ProcessMetrics::new(true);
        let mut usage = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        usage
            .observe_meter(
                UsageMeter::TokenUncachedInput,
                0,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        usage
            .observe_meter(
                UsageMeter::TokenOutput,
                7,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        usage
            .observe_meter(
                UsageMeter::ImageInputCount,
                2,
                UsageEvidenceSource::DerivedExact,
            )
            .unwrap();
        usage
            .observe_meter(
                UsageMeter::ImageOutputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            )
            .unwrap();
        let usage = UsageFact::freeze(usage, UsageFinality::NonFinal)
            .expect("usage should freeze")
            .fact;
        metrics.record_frozen_facts(
            DownstreamProtocol::Responses,
            Some(UpstreamProtocol::Openai),
            Some(&usage),
            None,
            &[],
        );

        for status in RatingStatus::ALL {
            let cost = metered_cost_fact(status);
            metrics.record_frozen_facts(
                DownstreamProtocol::Openai,
                Some(UpstreamProtocol::Openai),
                None,
                Some(&cost),
                &[],
            );
        }
        let free = free_cost_fact();
        metrics.record_frozen_facts(
            DownstreamProtocol::Openai,
            Some(UpstreamProtocol::Openai),
            None,
            Some(&free),
            &[],
        );

        for events in [governance_event(true), governance_event(false)] {
            metrics.record_frozen_facts(
                DownstreamProtocol::Openai,
                Some(UpstreamProtocol::Anthropic),
                None,
                None,
                &events,
            );
        }
        for (request_id, segment, outcome) in [
            (
                "4d730cf1-ea35-4c28-8bc0-a348517be392",
                TransformSegmentV3::Request,
                TransformOutcomeKind::Lossless,
            ),
            (
                "f90ac9b0-f61b-418a-a9ee-f9f402f7cd53",
                TransformSegmentV3::NonStreamResponse,
                TransformOutcomeKind::ControlledLossMajor,
            ),
            (
                "63449185-6d47-4db2-8c55-8cb23e5af04c",
                TransformSegmentV3::StreamResponse,
                TransformOutcomeKind::ObservationDegraded,
            ),
        ] {
            metrics.record_frozen_facts(
                DownstreamProtocol::Gemini,
                Some(UpstreamProtocol::Anthropic),
                None,
                None,
                &transform_event(request_id, segment, outcome),
            );
        }

        let body = metrics.encode_for_test();
        assert!(body.contains(
            "cyder_api_usage_facts_total{billability=\"billable\",completeness=\"partial\",finality=\"non_final\"} 1"
        ));
        assert_eq!(
            body.matches("cyder_api_usage_meter_observations_total{")
                .count(),
            7
        );
        assert!(body.contains(
            "meter=\"token.cache_write\",billability=\"billable\",state=\"not_applicable\""
        ));
        assert!(
            body.contains(
                "meter=\"token.cache_read\",billability=\"billable\",state=\"unavailable\""
            )
        );
        assert!(body.contains(
            "cyder_api_usage_quantity_total{meter=\"token.uncached_input\",billability=\"billable\",source=\"provider_reported\"} 0"
        ));
        assert_eq!(body.matches("cyder_api_usage_quantity_total{").count(), 5);

        for status in [
            "rated",
            "partially_rated",
            "unrated",
            "rating_failed",
            "not_billable",
        ] {
            assert!(body.contains(&format!(
                "cyder_api_cost_facts_total{{billing_mode=\"metered\",rating_status=\"{status}\"}} 1"
            )));
        }
        assert!(body.contains(
            "cyder_api_cost_facts_total{billing_mode=\"free\",rating_status=\"not_billable\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_cost_amount_picos_total{currency=\"USD\",amount_kind=\"calculated\"} 0"
        ));
        assert!(body.contains(
            "cyder_api_cost_amount_picos_total{currency=\"USD\",amount_kind=\"known_subtotal\"} 16"
        ));
        assert!(
            body.contains("cyder_api_governance_rejections_total{dimension=\"daily_tokens\"} 1")
        );
        assert!(body.contains(
            "cyder_api_governance_failures_total{failure=\"runtime_state_unavailable\"} 1"
        ));
        for (segment, outcome) in [
            ("request", "lossless"),
            ("non_stream_response", "controlled_loss_major"),
            ("stream_response", "observation_degraded"),
        ] {
            assert!(body.contains(&format!(
                "cyder_api_transform_segment_outcomes_total{{downstream_protocol=\"gemini\",upstream_protocol=\"anthropic\",segment=\"{segment}\",outcome=\"{outcome}\"}} 1"
            )));
        }
    }

    #[test]
    fn absent_facts_create_no_samples_and_transform_without_target_is_dropped_safely() {
        let metrics = ProcessMetrics::new(true);
        metrics.record_frozen_facts(DownstreamProtocol::Openai, None, None, None, &[]);
        let initial = metrics.encode_for_test();
        for name in [
            "cyder_api_usage_facts_total{",
            "cyder_api_cost_facts_total{",
            "cyder_api_governance_rejections_total{",
            "cyder_api_transform_segment_outcomes_total{",
        ] {
            assert!(!initial.contains(name));
        }

        let events = transform_event(
            "9250af02-ee74-4e96-8532-263ea86a3121",
            TransformSegmentV3::Request,
            TransformOutcomeKind::Lossless,
        );
        metrics.record_frozen_facts(DownstreamProtocol::Openai, None, None, None, &events);
        let body = metrics.encode_for_test();
        assert!(!body.contains("cyder_api_transform_segment_outcomes_total{"));
        assert!(body.contains(
            "cyder_api_prometheus_recording_failures_total{component=\"transform\",reason=\"internal_error\"} 1"
        ));
    }
}
