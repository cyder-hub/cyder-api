mod entity;
mod labels;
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
    ProviderUsageObservationLabels, RecordingFailureLabels, ScrapeLabels, TransformLabels,
    UsageFactLabels, UsageQuantityLabels,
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

use crate::config::PrometheusConfig;
use crate::logging::{RequestCompletionError, RequestCompletionFacts};
#[cfg(test)]
use cyder_domain::{
    cost::rating::v4::{CostFactStatusV4, CostFactV4},
    request_evidence::{v17::EvidenceEnvelopeV17, v18::EvidenceEnvelopeV18},
    usage::v2::{
        RequestUsageFact, UsageFactApplicability, UsageFactCompleteness, UsageFactFinality,
        UsageQuantityKey, UsageQuantityValue,
    },
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestRecordStatus, UpstreamProtocol},
    request_evidence::{DiagnosticDetailV5, DiagnosticEventV5},
    usage::v2::{UsageMeasure, UsageQuantitySource},
};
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
    usage_meter_observations: CounterFamily<ProviderUsageObservationLabels>,
    usage_quantity: CounterFamily<UsageQuantityLabels>,
    cost_facts: CounterFamily<CostFactLabels>,
    cost_amount_picos: CounterFamily<CostAmountLabels>,
    governance_rejections: CounterFamily<GovernanceDimensionLabels>,
    governance_failures: CounterFamily<GovernanceFailureLabels>,
    transform_segment_outcomes: CounterFamily<TransformLabels>,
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

    #[cfg(test)]
    pub(crate) fn record_terminal_graph(
        &self,
        envelope: &EvidenceEnvelopeV17,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        let usage_fact = envelope.usage_fact();
        let cost_fact = envelope.cost_fact();
        self.record_best_effort(RecordingComponent::Usage, |inner| {
            record_usage_fact_v2(inner, usage_fact, cost_fact);
        });
        if let Some(cost_fact) = cost_fact {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                record_cost_fact_v4(inner, cost_fact);
            });
        }
        self.record_diagnostic_metrics(
            envelope.request_record().downstream_protocol,
            envelope
                .request_record()
                .execution
                .as_ref()
                .map(|execution| execution.request_contract.wire_protocol()),
            diagnostic_events,
        );
    }

    #[cfg(test)]
    pub(crate) fn record_terminal_graph_v18(
        &self,
        envelope: &EvidenceEnvelopeV18,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        let usage_fact = envelope.usage_fact();
        let cost_fact = envelope.cost_fact().map(|value| value.calculation_fact());
        self.record_best_effort(RecordingComponent::Usage, |inner| {
            record_usage_fact_v2(inner, usage_fact, cost_fact);
        });
        if let Some(cost_fact) = cost_fact {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                record_cost_fact_v4(inner, cost_fact);
            });
        }
        self.record_diagnostic_metrics(
            envelope.request_record().downstream_protocol,
            envelope
                .request_record()
                .execution
                .as_ref()
                .map(|execution| execution.request_contract.wire_protocol()),
            diagnostic_events,
        );
    }

    #[cfg(test)]
    pub(crate) fn record_terminal_graph_v19(
        &self,
        envelope: &cyder_domain::request_evidence::v19::EvidenceEnvelopeV19,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        let cost = envelope.cost_fact();
        let no_wallet = cost.is_some_and(|fact| {
            fact.components()
                .iter()
                .all(|component| !component.accounting_mode().requires_wallet())
        });
        self.record_best_effort(RecordingComponent::Usage, |inner| {
            record_usage_fact_for_policy(inner, envelope.usage_fact(), no_wallet);
        });
        if let Some(cost) = cost {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                record_cost_parts(
                    inner,
                    cost.components()
                        .iter()
                        .any(|component| !component.accounting_mode().requires_wallet()),
                    cost.components()
                        .iter()
                        .any(|component| component.accounting_mode().requires_wallet()),
                    cost.status(),
                    cost.original_currency_subtotals(),
                );
            });
        }
        self.record_diagnostic_metrics(
            envelope.request_record().downstream_protocol,
            envelope
                .request_record()
                .execution
                .as_ref()
                .map(|execution| execution.request_contract.wire_protocol()),
            diagnostic_events,
        );
    }
    #[cfg(test)]
    pub(crate) fn record_terminal_graph_v21(
        &self,
        envelope: &cyder_domain::request_evidence::v21::EvidenceEnvelopeV21,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        let cost = envelope.cost_fact();
        let no_wallet = cost.is_some_and(|fact| {
            fact.components()
                .iter()
                .all(|component| !component.accounting_mode().requires_wallet())
        });
        self.record_best_effort(RecordingComponent::Usage, |inner| {
            record_usage_fact_for_policy(inner, envelope.usage_fact(), no_wallet);
        });
        if let Some(cost) = cost {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                record_cost_parts(
                    inner,
                    cost.components()
                        .iter()
                        .any(|component| !component.accounting_mode().requires_wallet()),
                    cost.components()
                        .iter()
                        .any(|component| component.accounting_mode().requires_wallet()),
                    cost.status(),
                    cost.original_currency_subtotals(),
                );
            });
        }
        self.record_diagnostic_metrics(
            envelope.request_record().downstream_protocol,
            envelope
                .request_record()
                .execution
                .as_ref()
                .map(|execution| execution.request_contract.wire_protocol()),
            diagnostic_events,
        );
    }

    pub(crate) fn record_terminal_v24(
        &self,
        terminal: &cyder_domain::request_evidence::v24::TerminalRecordV24,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        use cyder_domain::request_evidence::v22::{
            MoneyCurrencyV22, PricingStatusV22 as P, WalletSettlementStatusV22 as W,
        };
        let input = terminal.input();
        let data = &input.data;
        let no_wallet = !data
            .accounting_flags
            .contains(cyder_domain::request_evidence::v24::AccountingFlagsV24::WALLET_REQUIRED)
            && input.tools.iter().all(|t| {
                !t.accounting_flags.contains(
                    cyder_domain::request_evidence::v24::AccountingFlagsV24::WALLET_REQUIRED,
                )
            });
        self.record_best_effort(RecordingComponent::Usage, |inner| {
            record_native_usage_v24(inner, input, no_wallet)
        });
        if input.record.upstream_request_sent_after_ms.is_some() {
            self.record_best_effort(RecordingComponent::Cost, |inner| {
                let wallet = std::iter::once(data.primary_wallet_settlement_status)
                    .chain(input.tools.iter().map(|t| t.wallet_settlement_status))
                    .collect::<Vec<_>>();
                let any_wallet = wallet.iter().any(|s| *s != W::NotRequired);
                let any_no_wallet = wallet.contains(&W::NotRequired);
                let billing_mode = match (any_no_wallet, any_wallet) {
                    (true, true) => "mixed",
                    (false, true) => "metered",
                    _ => "free",
                };
                let statuses = std::iter::once(data.primary_pricing_status)
                    .chain(input.tools.iter().map(|t| t.pricing_status))
                    .collect::<Vec<_>>();
                let status = if statuses.iter().all(|s| *s == P::Rated) {
                    P::Rated
                } else if statuses.contains(&P::RatingFailed) {
                    P::RatingFailed
                } else if statuses.contains(&P::Rated) || statuses.contains(&P::PartiallyRated) {
                    P::PartiallyRated
                } else if statuses.iter().all(|s| *s == P::NotBillable) {
                    P::NotBillable
                } else {
                    P::Unrated
                };
                let rating_status = match status {
                    P::Rated => "rated",
                    P::PartiallyRated => "partially_rated",
                    P::Unrated => "unrated",
                    P::RatingFailed => "rating_failed",
                    P::NotBillable => "not_billable",
                };
                increment_counter(
                    inner,
                    &inner.cost_facts.get_or_create_owned(&CostFactLabels {
                        billing_mode,
                        rating_status,
                    }),
                    1,
                    RecordingComponent::Cost,
                );
                for (currency, amount, pricing_status) in std::iter::once((
                    data.primary_pricing_currency_code,
                    data.primary_amount_picos,
                    data.primary_pricing_status,
                ))
                .chain(
                    input
                        .tools
                        .iter()
                        .map(|t| (t.pricing_currency_code, t.amount_picos, t.pricing_status)),
                ) {
                    let Some(currency) = currency else {
                        continue;
                    };
                    increment_counter(
                        inner,
                        &inner
                            .cost_amount_picos
                            .get_or_create_owned(&CostAmountLabels {
                                currency: match currency {
                                    MoneyCurrencyV22::Usd => "USD",
                                    MoneyCurrencyV22::Cny => "CNY",
                                }
                                .to_owned(),
                                amount_kind: if pricing_status == P::Rated {
                                    "calculated"
                                } else {
                                    "known_subtotal"
                                },
                            }),
                        amount.get() as u64,
                        RecordingComponent::Cost,
                    );
                }
            });
        }
        self.record_diagnostic_metrics(
            input.record.downstream_protocol,
            data.detail_json.request_contract.map(|c| c.wire_protocol()),
            diagnostic_events,
        );
    }

    fn record_diagnostic_metrics(
        &self,
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: Option<UpstreamProtocol>,
        diagnostic_events: &[DiagnosticEventV5],
    ) {
        self.record_best_effort(RecordingComponent::Governance, |inner| {
            for event in diagnostic_events {
                match event.detail() {
                    DiagnosticDetailV5::GovernanceRejected(detail) => increment_counter(
                        inner,
                        &inner.governance_rejections.get_or_create_owned(
                            &GovernanceDimensionLabels::from(detail.dimension),
                        ),
                        1,
                        RecordingComponent::Governance,
                    ),
                    DiagnosticDetailV5::GovernanceFailed(detail) => increment_counter(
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
                let DiagnosticDetailV5::TransformSegmentSummarized(detail) = event.detail() else {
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
    pub(crate) fn encode_for_test(&self) -> String {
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

#[cfg(test)]
fn record_usage_fact_v2(
    inner: &ProcessMetricsInner,
    fact: &RequestUsageFact,
    cost: Option<&CostFactV4>,
) {
    let no_wallet = cost.is_some_and(|cost| {
        cost.components()
            .iter()
            .all(|component| component.billing_mode == cyder_domain::enums::BillingMode::Free)
    });
    record_usage_fact_for_policy(inner, fact, no_wallet);
}

#[cfg(test)]
fn record_usage_fact_for_policy(
    inner: &ProcessMetricsInner,
    fact: &RequestUsageFact,
    no_wallet: bool,
) {
    let billability = if fact.applicability() == UsageFactApplicability::NotApplicable || no_wallet
    {
        "not_billable"
    } else {
        "billable"
    };
    increment_counter(
        inner,
        &inner.usage_facts.get_or_create_owned(&UsageFactLabels {
            billability,
            completeness: match fact.completeness() {
                UsageFactCompleteness::Complete => "complete",
                UsageFactCompleteness::Partial => "partial",
            },
            finality: match fact.finality() {
                UsageFactFinality::Final => "final",
                UsageFactFinality::NonFinal => "non_final",
            },
        }),
        u64::from(fact.request_count()),
        RecordingComponent::Usage,
    );
    for component in fact.components() {
        for quantity in component.quantities() {
            let meter = usage_quantity_family(quantity.key);
            let state = match quantity.value {
                UsageQuantityValue::Known {
                    source: UsageQuantitySource::ProviderReported,
                    ..
                } => "known_provider_reported",
                UsageQuantityValue::Known { .. } => "known_gateway_observed",
                UsageQuantityValue::Unknown { .. } => "unavailable",
                UsageQuantityValue::NotApplicable => "not_applicable",
            };
            increment_counter(
                inner,
                &inner.usage_meter_observations.get_or_create_owned(
                    &ProviderUsageObservationLabels {
                        meter,
                        billability,
                        state,
                    },
                ),
                1,
                RecordingComponent::Usage,
            );
            let UsageQuantityValue::Known { quantity, source } = quantity.value else {
                continue;
            };
            let source = match source {
                UsageQuantitySource::ProviderReported => "provider_reported",
                UsageQuantitySource::GatewayObserved => "gateway_observed",
                UsageQuantitySource::ContractGuaranteed => "contract_guaranteed",
                UsageQuantitySource::CalculatedResidual => "calculated_residual",
            };
            increment_counter(
                inner,
                &inner
                    .usage_quantity
                    .get_or_create_owned(&UsageQuantityLabels {
                        meter,
                        billability,
                        source,
                    }),
                quantity,
                RecordingComponent::Usage,
            );
        }
    }
}

fn record_native_usage_v24(
    inner: &ProcessMetricsInner,
    input: &cyder_domain::request_evidence::v24::TerminalRecordInputV24,
    no_wallet: bool,
) {
    use cyder_domain::request_evidence::v22::UsageStatusV22;
    let sent = input.record.upstream_request_sent_after_ms.is_some();
    let billability = if !sent || no_wallet {
        "not_billable"
    } else {
        "billable"
    };
    let status = input.data.primary_usage_flags.request_status();
    increment_counter(
        inner,
        &inner.usage_facts.get_or_create_owned(&UsageFactLabels {
            billability,
            completeness: if matches!(status, None | Some(UsageStatusV22::FinalComplete)) {
                "complete"
            } else {
                "partial"
            },
            finality: if status == Some(UsageStatusV22::NonFinal) {
                "non_final"
            } else {
                "final"
            },
        }),
        u64::from(sent),
        RecordingComponent::Usage,
    );
    for quantity in input
        .data
        .billing_json
        .usage
        .iter()
        .chain(input.tools.iter().flat_map(|t| t.billing_json.usage.iter()))
    {
        let meter = match quantity.measure {
            UsageMeasure::Token => "token",
            UsageMeasure::Image => "image",
        };
        let state = match quantity.source {
            Some(UsageQuantitySource::ProviderReported) => "known_provider_reported",
            Some(_) => "known_gateway_observed",
            None => "unavailable",
        };
        increment_counter(
            inner,
            &inner
                .usage_meter_observations
                .get_or_create_owned(&ProviderUsageObservationLabels {
                    meter,
                    billability,
                    state,
                }),
            1,
            RecordingComponent::Usage,
        );
        if let Some(value) = quantity.quantity {
            let source = match quantity.source.expect("validated native quantity source") {
                UsageQuantitySource::ProviderReported => "provider_reported",
                UsageQuantitySource::GatewayObserved => "gateway_observed",
                UsageQuantitySource::ContractGuaranteed => "contract_guaranteed",
                UsageQuantitySource::CalculatedResidual => "calculated_residual",
            };
            increment_counter(
                inner,
                &inner
                    .usage_quantity
                    .get_or_create_owned(&UsageQuantityLabels {
                        meter,
                        billability,
                        source,
                    }),
                value.get() as u64,
                RecordingComponent::Usage,
            );
        }
    }
}

#[cfg(test)]
const fn usage_quantity_family(key: UsageQuantityKey) -> &'static str {
    match key.measure {
        UsageMeasure::Token => "token",
        UsageMeasure::Image => "image",
    }
}

#[cfg(test)]
fn record_cost_fact_v4(inner: &ProcessMetricsInner, fact: &CostFactV4) {
    let any_free = fact
        .components()
        .iter()
        .any(|component| component.billing_mode == cyder_domain::enums::BillingMode::Free);
    let any_metered = fact
        .components()
        .iter()
        .any(|component| component.billing_mode == cyder_domain::enums::BillingMode::Metered);
    record_cost_parts(
        inner,
        any_free,
        any_metered,
        fact.status(),
        fact.original_currency_subtotals(),
    );
}

#[cfg(test)]
fn record_cost_parts(
    inner: &ProcessMetricsInner,
    any_free: bool,
    any_metered: bool,
    status: CostFactStatusV4,
    subtotals: &[cyder_domain::cost::rating::v4::CurrencySubtotalV4],
) {
    let billing_mode = match (any_free, any_metered) {
        (true, true) => "mixed",
        (false, true) => "metered",
        _ => "free",
    };
    let rating_status = match status {
        CostFactStatusV4::Rated => "rated",
        CostFactStatusV4::PartiallyRated => "partially_rated",
        CostFactStatusV4::Unrated => "unrated",
        CostFactStatusV4::RatingFailed => "rating_failed",
        CostFactStatusV4::NotBillable => "not_billable",
    };
    increment_counter(
        inner,
        &inner.cost_facts.get_or_create_owned(&CostFactLabels {
            billing_mode,
            rating_status,
        }),
        1,
        RecordingComponent::Cost,
    );
    let amount_kind = if status == CostFactStatusV4::Rated {
        "calculated"
    } else {
        "known_subtotal"
    };
    for subtotal in subtotals {
        let Ok(amount_picos) = u64::try_from(subtotal.amount_picos) else {
            inner.record_failure_unchecked(
                RecordingComponent::Cost,
                RecordingFailureReason::InternalError,
            );
            continue;
        };
        increment_counter(
            inner,
            &inner
                .cost_amount_picos
                .get_or_create_owned(&CostAmountLabels {
                    currency: subtotal.currency.as_str().to_string(),
                    amount_kind,
                }),
            amount_picos,
            RecordingComponent::Cost,
        );
    }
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
            .get_or_create(&ProviderUsageObservationLabels {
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
    }

    #[test]
    fn disabled_process_metrics_are_a_side_effect_free_noop() {
        let metrics = ProcessMetrics::new(false);
        metrics.record_scrape_result(ScrapeResult::Success);
        metrics.record_failure(
            RecordingComponent::Proxy,
            RecordingFailureReason::InternalError,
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
        let expected_labels: [(&str, &[&str]); 17] = [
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
            18
        );
        for retired in [
            "operations_rule_",
            "operations_notification_",
            "operations_delivery_",
        ] {
            assert!(
                !body.contains(retired),
                "retired M13 metric family: {retired}"
            );
        }
        assert!(!body.contains("_created"));
        assert_eq!(body.matches("# EOF\n").count(), 1);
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
}
