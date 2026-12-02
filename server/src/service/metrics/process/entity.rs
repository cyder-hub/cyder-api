use std::{collections::HashSet, fmt, hash::Hash, sync::Mutex};

use prometheus_client::{
    collector::Collector,
    encoding::{DescriptorEncoder, EncodeLabelSet, EncodeMetric},
    metrics::{counter::Counter, family::Family, histogram::Histogram},
    registry::Unit,
};

use crate::logging::{RequestCompletionError, RequestCompletionFacts};
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::RequestRecordStatus;

use super::{
    CounterFamily, EntityBudgetLabels, GaugeFamily, REQUEST_DURATION_BUCKETS_SECONDS,
    checked_counter_increment, labels,
};
use super::{EntityMetricFamily, request_duration_histogram};

pub(super) const ENTITY_SERIES_LIMIT: usize = 4_096;
pub(super) const ENTITY_HISTOGRAM_SERIES_PER_LABEL_SET: usize =
    REQUEST_DURATION_BUCKETS_SECONDS.len() + 3;

type EntityDurationFamily = Family<EntityDurationLabels, Histogram, fn() -> Histogram>;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) struct ProviderApiKey {
    provider_id: i64,
    channel_type: &'static str,
    api_id: &'static str,
}

impl ProviderApiKey {
    pub(super) const fn try_new(provider_id: i64, channel_api: ChannelApiIdentity) -> Option<Self> {
        if provider_id <= 0 {
            return None;
        }
        Some(Self {
            provider_id,
            channel_type: channel_api.channel_type.as_str(),
            api_id: channel_api.api_id.as_str(),
        })
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct EntityRequestLabels {
    provider_id: i64,
    channel_type: &'static str,
    api_id: &'static str,
    result: &'static str,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct EntityErrorLabels {
    provider_id: i64,
    channel_type: &'static str,
    api_id: &'static str,
    error_code: &'static str,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, EncodeLabelSet)]
struct EntityDurationLabels {
    provider_id: i64,
    channel_type: &'static str,
    api_id: &'static str,
}

#[derive(Debug)]
struct FamilyBudget<K> {
    label_sets: HashSet<K>,
    series: usize,
    overflowed: bool,
}

impl<K> Default for FamilyBudget<K> {
    fn default() -> Self {
        Self {
            label_sets: HashSet::new(),
            series: 0,
            overflowed: false,
        }
    }
}

impl<K: Copy + Eq + Hash> FamilyBudget<K> {
    fn reserve(&mut self, key: K, series_cost: usize) -> Reservation {
        if self.overflowed {
            return Reservation::Disabled;
        }
        if self.label_sets.contains(&key) {
            return Reservation::Allowed;
        }
        let Some(next) = self.series.checked_add(series_cost) else {
            self.overflowed = true;
            return Reservation::Overflowed;
        };
        if next > ENTITY_SERIES_LIMIT {
            self.overflowed = true;
            return Reservation::Overflowed;
        }
        self.label_sets.insert(key);
        self.series = next;
        Reservation::Allowed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reservation {
    Allowed,
    Overflowed,
    Disabled,
}

#[derive(Debug, Default)]
struct EntityBudgetState {
    requests: FamilyBudget<EntityRequestLabels>,
    errors: FamilyBudget<EntityErrorLabels>,
    duration: FamilyBudget<EntityDurationLabels>,
}

#[derive(Debug)]
pub(super) struct EntityMetrics {
    requests: Family<EntityRequestLabels, Counter>,
    errors: Family<EntityErrorLabels, Counter>,
    duration: EntityDurationFamily,
    budgets: Mutex<EntityBudgetState>,
    budget_exceeded: GaugeFamily<EntityBudgetLabels>,
    budget_overflows: CounterFamily<EntityBudgetLabels>,
}

impl EntityMetrics {
    pub(super) fn new(
        budget_exceeded: GaugeFamily<EntityBudgetLabels>,
        budget_overflows: CounterFamily<EntityBudgetLabels>,
    ) -> Self {
        Self {
            requests: Family::default(),
            errors: Family::default(),
            duration: Family::new_with_constructor(request_duration_histogram as fn() -> Histogram),
            budgets: Mutex::new(EntityBudgetState::default()),
            budget_exceeded,
            budget_overflows,
        }
    }

    pub(super) fn record_completion(&self, key: ProviderApiKey, facts: &RequestCompletionFacts) {
        self.record_request(key, labels::request_status(facts.request_status));
        if facts.request_status == RequestRecordStatus::Error {
            self.record_error(key, entity_error_code(facts.error_code));
        }
        self.record_duration(key, facts.duration_ms.max(0) as f64 / 1_000.0);
    }

    fn record_request(&self, key: ProviderApiKey, result: &'static str) {
        let labels = EntityRequestLabels {
            provider_id: key.provider_id,
            channel_type: key.channel_type,
            api_id: key.api_id,
            result,
        };
        if !self.reserve(EntityMetricFamily::Requests, |state| {
            state.requests.reserve(labels, 1)
        }) {
            return;
        }
        increment(&self.requests.get_or_create_owned(&labels));
    }

    fn record_error(&self, key: ProviderApiKey, error_code: &'static str) {
        let labels = EntityErrorLabels {
            provider_id: key.provider_id,
            channel_type: key.channel_type,
            api_id: key.api_id,
            error_code,
        };
        if !self.reserve(EntityMetricFamily::Errors, |state| {
            state.errors.reserve(labels, 1)
        }) {
            return;
        }
        increment(&self.errors.get_or_create_owned(&labels));
    }

    fn record_duration(&self, key: ProviderApiKey, seconds: f64) {
        let labels = EntityDurationLabels {
            provider_id: key.provider_id,
            channel_type: key.channel_type,
            api_id: key.api_id,
        };
        if !self.reserve(EntityMetricFamily::Duration, |state| {
            state
                .duration
                .reserve(labels, ENTITY_HISTOGRAM_SERIES_PER_LABEL_SET)
        }) {
            return;
        }
        self.duration.get_or_create(&labels).observe(seconds);
    }

    fn reserve(
        &self,
        family: EntityMetricFamily,
        reserve: impl FnOnce(&mut EntityBudgetState) -> Reservation,
    ) -> bool {
        let reservation = {
            let mut state = self
                .budgets
                .lock()
                .expect("entity metric budget state lock poisoned");
            reserve(&mut state)
        };
        match reservation {
            Reservation::Allowed => true,
            Reservation::Disabled => false,
            Reservation::Overflowed => {
                match family {
                    EntityMetricFamily::Requests => self.requests.clear(),
                    EntityMetricFamily::Errors => self.errors.clear(),
                    EntityMetricFamily::Duration => self.duration.clear(),
                }
                let labels = EntityBudgetLabels::from(family);
                self.budget_exceeded.get_or_create(&labels).set(1);
                self.budget_overflows.get_or_create(&labels).inc();
                crate::warn_event!(
                    "prometheus.entity_series_budget_exceeded",
                    family = family.as_str(),
                    series_limit = ENTITY_SERIES_LIMIT,
                );
                false
            }
        }
    }

    #[cfg(test)]
    fn budget_snapshot(&self, family: EntityMetricFamily) -> (usize, bool) {
        let state = self.budgets.lock().expect("budget lock should be healthy");
        match family {
            EntityMetricFamily::Requests => (state.requests.series, state.requests.overflowed),
            EntityMetricFamily::Errors => (state.errors.series, state.errors.overflowed),
            EntityMetricFamily::Duration => (state.duration.series, state.duration.overflowed),
        }
    }
}

impl Collector for EntityMetrics {
    fn encode(&self, mut encoder: DescriptorEncoder) -> Result<(), fmt::Error> {
        let (requests_enabled, errors_enabled, duration_enabled) = {
            let state = self.budgets.lock().map_err(|_| fmt::Error)?;
            (
                !state.requests.overflowed,
                !state.errors.overflowed,
                !state.duration.overflowed,
            )
        };
        if requests_enabled && !self.requests.is_empty() {
            let metric_encoder = encoder.encode_descriptor(
                "provider_channel_api_requests",
                "Terminal requests with a frozen provider and Channel API target",
                None,
                self.requests.metric_type(),
            )?;
            self.requests.encode(metric_encoder)?;
        }
        if errors_enabled && !self.errors.is_empty() {
            let metric_encoder = encoder.encode_descriptor(
                "provider_channel_api_errors",
                "Terminal errors with a frozen provider and Channel API target",
                None,
                self.errors.metric_type(),
            )?;
            self.errors.encode(metric_encoder)?;
        }
        if duration_enabled && !self.duration.is_empty() {
            let unit = Unit::Seconds;
            let metric_encoder = encoder.encode_descriptor(
                "provider_channel_api_request_duration",
                "Full request lifetime with a frozen provider and Channel API target",
                Some(&unit),
                self.duration.metric_type(),
            )?;
            self.duration.encode(metric_encoder)?;
        }
        Ok(())
    }
}

fn increment(counter: &Counter) {
    let _ = checked_counter_increment(counter, 1);
}

const fn entity_error_code(error: Option<RequestCompletionError>) -> &'static str {
    match error {
        Some(error) => error.as_str(),
        None => "unclassified",
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, thread};

    use super::*;
    use crate::service::metrics::process::ProcessMetrics;
    use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

    fn fixture() -> (ProcessMetrics, Arc<EntityMetrics>) {
        let metrics = ProcessMetrics::new(true);
        let entity = Arc::clone(
            &metrics
                .inner
                .as_ref()
                .expect("metrics should be enabled")
                .entity_metrics,
        );
        (metrics, entity)
    }

    fn key(value: i64) -> ProviderApiKey {
        ProviderApiKey::try_new(
            value,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
        )
        .expect("positive Provider IDs and declared API identity should be valid")
    }

    fn sample_count(body: &str, metric_name: &str) -> usize {
        body.lines()
            .filter(|line| {
                line.starts_with(metric_name)
                    && line
                        .as_bytes()
                        .get(metric_name.len())
                        .is_some_and(|byte| matches!(byte, b'{' | b' '))
            })
            .count()
    }

    fn histogram_series_count(body: &str, metric_name: &str) -> usize {
        body.lines()
            .filter(|line| !line.starts_with('#') && line.starts_with(metric_name))
            .count()
    }

    #[test]
    fn request_counter_budget_honors_4095_4096_4097_and_disables_only_its_family() {
        let (metrics, entity) = fixture();
        for value in 1..=4_095 {
            entity.record_request(key(value), "success");
        }
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Requests),
            (4_095, false)
        );
        let body = metrics.encode_for_test();
        assert_eq!(
            sample_count(&body, "cyder_api_provider_channel_api_requests_total"),
            4_095
        );

        entity.record_request(key(4_096), "success");
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Requests),
            (4_096, false)
        );
        let body = metrics.encode_for_test();
        assert_eq!(
            sample_count(&body, "cyder_api_provider_channel_api_requests_total"),
            4_096
        );

        entity.record_request(key(4_097), "success");
        entity.record_request(key(1), "success");
        entity.record_error(key(1), "upstream_response_error");
        let body = metrics.encode_for_test();
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Requests),
            (4_096, true)
        );
        assert!(!body.contains("cyder_api_provider_channel_api_requests_total{"));
        assert!(body.contains(
            "cyder_api_provider_channel_api_errors_total{provider_id=\"1\",channel_type=\"OPENAI\",api_id=\"responses\",error_code=\"upstream_response_error\"} 1"
        ));
        assert!(
            body.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"requests\"} 1")
        );
        assert!(
            body.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"requests\"} 1"
            )
        );
    }

    #[test]
    fn error_counter_budget_honors_4095_4096_4097() {
        let (metrics, entity) = fixture();
        for value in 1..=4_095 {
            entity.record_error(key(value), "unclassified");
        }
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Errors),
            (4_095, false)
        );
        assert_eq!(
            sample_count(
                &metrics.encode_for_test(),
                "cyder_api_provider_channel_api_errors_total"
            ),
            4_095
        );
        entity.record_error(key(4_096), "unclassified");
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Errors),
            (4_096, false)
        );
        assert_eq!(
            sample_count(
                &metrics.encode_for_test(),
                "cyder_api_provider_channel_api_errors_total"
            ),
            4_096
        );
        entity.record_error(key(4_097), "unclassified");
        let body = metrics.encode_for_test();
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Errors),
            (4_096, true)
        );
        assert!(!body.contains("cyder_api_provider_channel_api_errors_total{"));
        assert!(body.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"errors\"} 1"));
        assert!(
            body.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"errors\"} 1"
            )
        );
    }

    #[test]
    fn histogram_budget_counts_actual_seventeen_series_per_pair() {
        let (metrics, entity) = fixture();
        for value in 1..=240 {
            entity.record_duration(key(value), 0.25);
        }
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Duration),
            (4_080, false)
        );
        let body = metrics.encode_for_test();
        assert_eq!(
            histogram_series_count(
                &body,
                "cyder_api_provider_channel_api_request_duration_seconds"
            ),
            4_080,
            "14 explicit buckets plus +Inf, sum and count must consume 17 series"
        );
        assert!(!body.contains("_created"));

        entity.record_duration(key(241), 0.25);
        entity.record_duration(key(1), 0.5);
        let body = metrics.encode_for_test();
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Duration),
            (4_080, true)
        );
        assert!(!body.contains("cyder_api_provider_channel_api_request_duration_seconds"));
        assert!(
            body.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"duration\"} 1")
        );
        assert!(
            body.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"duration\"} 1"
            )
        );
    }

    #[test]
    fn concurrent_creation_never_exceeds_budget_or_repeats_overflow_and_new_process_resets() {
        let (metrics, entity) = fixture();
        let workers = (0..8)
            .map(|worker| {
                let entity = Arc::clone(&entity);
                thread::spawn(move || {
                    let start = worker * 625 + 1;
                    let end = start + 625;
                    for value in start..end {
                        entity.record_request(key(i64::from(value)), "success");
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().expect("budget worker should join");
        }
        let body = metrics.encode_for_test();
        assert_eq!(
            entity.budget_snapshot(EntityMetricFamily::Requests),
            (4_096, true)
        );
        assert!(!body.contains("cyder_api_provider_channel_api_requests_total{"));
        assert!(
            body.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"requests\"} 1"
            )
        );

        for value in 1..=5_000 {
            entity.record_request(key(value), "success");
        }
        let sticky = metrics.encode_for_test();
        assert!(!sticky.contains("cyder_api_provider_channel_api_requests_total{"));
        assert!(
            sticky.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"requests\"} 1"
            )
        );

        let (fresh_metrics, fresh_entity) = fixture();
        fresh_entity.record_request(key(1), "success");
        let fresh = fresh_metrics.encode_for_test();
        assert!(fresh.contains(
            "cyder_api_provider_channel_api_requests_total{provider_id=\"1\",channel_type=\"OPENAI\",api_id=\"responses\",result=\"success\"} 1"
        ));
        assert!(
            fresh.contains("cyder_api_prometheus_entity_budget_exceeded{family=\"requests\"} 0")
        );
        assert!(
            fresh.contains(
                "cyder_api_prometheus_entity_budget_overflows_total{family=\"requests\"} 0"
            )
        );
    }
}
