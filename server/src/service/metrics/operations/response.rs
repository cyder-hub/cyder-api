//! Closed operator DTOs with exact amounts/quantities and bounded quantiles.
//! Parent timing is never relabelled as independent tool-component timing.
use super::{OperationsDefinition, OperationsOptionInput, ResolvedOperations, wire_filters};
use cyder_database::statistics::{
    StatisticsOperationsTotals,
    facts::{
        FactOperationsOptionsSnapshot as StatisticsOperationsOptionsSnapshot,
        FactOperationsPeriod as StatisticsOperationsPeriod,
        FactOperationsSnapshot as StatisticsOperationsSnapshot,
    },
};
use cyder_domain::statistics::{
    KnownQuantity, TokenTotals,
    buckets::StatisticsBucket,
    comparison::*,
    operations::*,
    quality::*,
    v22::{RequestUsageTotalsV22, StatisticsTotalsV22},
};
use serde_json::{Value, json};

fn quantity(v: KnownQuantity) -> Value {
    json!({"known_sum":v.known_sum.to_string(),"known_samples":v.known_samples.to_string(),"unknown_samples":v.unknown_samples.to_string()})
}
fn tokens(v: TokenTotals, summary: &RequestUsageTotalsV22) -> Result<Value, String> {
    Ok(json!({
        "uncached_input":quantity(v.uncached_input),"cache_write_input":quantity(v.cache_write_input),
        "cache_read_input":quantity(v.cache_read_input),"output":quantity(v.output),
        "input_known_lower_bound":summary.input_tokens.known_sum.to_string(),
        "total_known_lower_bound":summary.known_token_lower_bound.known_sum.to_string(),
        "cache_ratio":{"read_tokens":v.cache_ratio.read_tokens.to_string(),"total_input_tokens":v.cache_ratio.total_input_tokens.to_string(),"valid_samples":v.cache_ratio.valid_components.to_string()}
    }))
}
fn usage(v: &RequestUsageTotalsV22) -> Value {
    json!({"known_token_lower_bound":quantity(v.known_token_lower_bound),"input_tokens":quantity(v.input_tokens),"cache_read_input_tokens":quantity(v.cache_read_input_tokens),"output_tokens":quantity(v.output_tokens),"input_images":quantity(v.input_images),"output_images":quantity(v.output_images),"cache_ratio":{"read_tokens":v.cache_ratio.read_tokens.to_string(),"total_input_tokens":v.cache_ratio.total_input_tokens.to_string(),"valid_samples":v.cache_ratio.valid_components.to_string()}})
}
fn gaps(v: OperationsGapCounts) -> Value {
    json!({"unpriced":v.unpriced.to_string(),"unknown_usage":v.unknown_usage.to_string(),"uncertain_settlement":v.uncertain_settlement.to_string()})
}
fn money(v: &OperationsMoneyTotals) -> Value {
    json!({
        "source_picos":v.source_picos.iter().map(|(c,a)|(c.as_str().to_owned(),Value::String(a.to_string()))).collect::<serde_json::Map<_,_>>(),
        "known_usd_picos":v.known_usd_picos.to_string(),
        "usd_value_picos":(v.affected_requests==0 && v.affected_components==0).then(||v.known_usd_picos.to_string()),
        "known_source_components":v.known_source_components.to_string(),"known_usd_components":v.known_usd_components.to_string(),
        "unknown_amount_components":v.unknown_amount_components.to_string(),"excluded_components":v.excluded_components.to_string(),
        "affected_requests":v.affected_requests.to_string(),"affected_components":v.affected_components.to_string(),
        "request_gaps":gaps(v.request_gaps),"component_gaps":gaps(v.component_gaps),
        "complete":v.affected_requests==0 && v.affected_components==0,
    })
}
fn wallet(v: &OperationsWalletTotals) -> Value {
    json!({
        "currencies":v.currencies.iter().map(|(currency,totals)|(currency.as_str().to_owned(),json!({
            "known_debit_picos":totals.known_debit_picos.to_string(),"known_requests":totals.known_requests.to_string(),
            "unknown_requests":totals.unknown_requests.to_string(),"partial_requests":totals.partial_requests.to_string(),
        }))).collect::<serde_json::Map<_,_>>(),
        "unknown_requests":v.unknown_requests.to_string(),"excluded_requests":v.excluded_requests.to_string(),
    })
}
fn ratio(v: Option<QualityRatio>) -> Value {
    v.map(|v| json!({"numerator":v.numerator.to_string(),"denominator":v.denominator.to_string()}))
        .unwrap_or(Value::Null)
}
fn quantile(v: Option<QualityQuantile>) -> Value {
    v.map(|v| {
        json!({"lower_ms":v.lower_ms,"upper_ms":v.upper_ms,"overflow":v.overflow,
        "sample_count":v.sample_count.to_string(),"rank":v.rank.to_string(),"unstable":v.unstable})
    })
    .unwrap_or(Value::Null)
}
fn timing(v: &QualityMetric) -> Value {
    let h = v.histogram.snapshot();
    json!({"valid_samples":h.count.to_string(),"missing_samples":v.missing_samples.to_string(),"not_applicable_samples":v.not_applicable_samples.to_string(),
        "sum_ms":h.sum_ms.to_string(),"min_ms":h.min_ms,"max_ms":h.max_ms,"mean_ms":ratio(v.histogram.mean_ms()),
        "p95":quantile(v.histogram.quantile(QualityPercentile::P95)),"p99":quantile(v.histogram.quantile(QualityPercentile::P99))})
}
fn output_rate(rate: QualityOutputRate) -> Result<Value, String> {
    Ok(
        json!({"output_tokens":rate.output_tokens.to_string(),"interval_ms":rate.interval_ms.to_string(),"valid_samples":rate.valid_samples.to_string(),"missing_samples":rate.missing_samples.to_string(),"not_applicable_samples":rate.not_applicable_samples.to_string(),"tokens_per_second":ratio(rate.tokens_per_second().map_err(|e|e.to_string())?)}),
    )
}
fn totals(v: &StatisticsOperationsTotals) -> Result<Value, String> {
    let q = &v.quality;
    let r = v.totals.requests;
    Ok(json!({
        "requests":{"total":r.total().map_err(|e|e.to_string())?.to_string(),"success":r.success.to_string(),"error":r.error.to_string(),"cancelled":r.cancelled.to_string()},
        "owner_count":v.totals.owner_count.to_string(),"usage":usage(&v.totals.usage),"tokens":tokens(v.totals.tokens, &v.totals.usage)?,
        "quantities":v.totals.quantities.iter().map(|(key,value)|json!({"key":key,"quantity":quantity(*value)})).collect::<Vec<_>>(),
        "valuation":money(&v.totals.valuation),"cost":money(&v.totals.cost),
        "wallet":v.totals.wallet.as_ref().map(wallet),"wallet_usd":money(&v.totals.wallet_usd),
        "quality":{"scope":"PARENT_REQUEST","definition":OperationsDefinition::CURRENT,
            "total_duration":timing(&q.total_duration),"first_response":timing(&q.first_response),"ttft":timing(&q.ttft),
            "generation_output_rate":output_rate(q.output_rate)?,"end_to_end_output_rate":output_rate(q.end_to_end_output_rate)?,
            "invalid_timing_count":v.invalid_timing_count.to_string(),"upstream_429_count":v.upstream_429_count.to_string(),
            "upstream_availability_failure_count":v.upstream_availability_failure_count.to_string()},
    }))
}
fn period(v: &StatisticsOperationsPeriod, buckets: &[StatisticsBucket]) -> Result<Value, String> {
    if v.trend.len() != buckets.len() {
        return Err("operations trend length mismatch".into());
    }
    Ok(json!({"range":v.range,"query_complete":v.query_complete,
        "totals":totals(&v.totals)?,"trend":v.trend.iter().zip(buckets).map(|(v,b)|Ok(json!({"bucket":b,"totals":totals(v)?}))).collect::<Result<Vec<_>,String>>()?}))
}
fn group(v: OperationsGroup) -> Value {
    match v {
        OperationsGroup::Physical(id) => json!({"kind":"PHYSICAL","id":id.to_string()}),
        OperationsGroup::Logical(id) => json!({"kind":"LOGICAL","id":id.to_string()}),
        OperationsGroup::PhysicalDirect => json!({"kind":"PHYSICAL_DIRECT","id":null}),
        OperationsGroup::Unknown => json!({"kind":"UNKNOWN","id":null}),
    }
}
fn comparison_reasons(v: &ComparisonCoverageAssessment) -> Result<Vec<&'static str>, String> {
    v.reasons
        .iter()
        .map(|reason| {
            if *reason == ComparisonCoverageReason::PreviousUnavailable {
                Ok("PREVIOUS_UNAVAILABLE")
            } else {
                Err("invalid fact comparison reason".into())
            }
        })
        .collect()
}

fn change(v: ComparisonChange) -> Value {
    let signed = |v: SignedComparisonValue| json!({"negative":v.negative,"magnitude":v.magnitude.to_string()});
    let unavailable = v.unavailable.map(|v| match v {
        ComparisonChangeUnavailable::IncompleteCoverage => "INCOMPLETE_COVERAGE",
        ComparisonChangeUnavailable::MissingMetric => "MISSING_METRIC",
        ComparisonChangeUnavailable::ZeroBaseline => "ZERO_BASELINE",
    });
    json!({"absolute":v.absolute.map(signed),"relative":v.relative.map(|v|json!({"change":signed(v.change),"baseline":v.baseline.to_string()})),"unavailable":unavailable})
}
fn money_value(v: &StatisticsOperationsTotals, metric: OperationsMoneyMetric) -> Option<u128> {
    let m = match metric {
        OperationsMoneyMetric::Valuation => &v.totals.valuation,
        OperationsMoneyMetric::Cost => &v.totals.cost,
        OperationsMoneyMetric::WalletDebit => &v.totals.wallet_usd,
    };
    (m.affected_requests == 0 && m.affected_components == 0)
        .then(|| u128::try_from(m.known_usd_picos).ok())
        .flatten()
}
pub(super) fn page(
    plan: &ResolvedOperations,
    v: &StatisticsOperationsSnapshot,
) -> Result<Value, String> {
    let selection = v.plan.selection;
    let previous = v
        .previous
        .as_ref()
        .map(|p| period(p, &v.plan.previous_buckets))
        .transpose()?;
    let adjustments = v.plan.adjustments;
    let current = &v.current.totals;
    let previous_totals = v.previous.as_ref().map(|p| &p.totals);
    let count = |v: &StatisticsOperationsTotals| {
        v.totals
            .requests
            .total()
            .map(u128::from)
            .map_err(|e| e.to_string())
    };
    let complete_output = |v: &StatisticsOperationsTotals| {
        (v.totals.tokens.output.unknown_samples == 0).then_some(v.totals.tokens.output.known_sum)
    };
    let previous_unavailable = v.plan.previous_unavailable.map(|v| match v {
        ComparisonPreviousUnavailable::BeforeEpoch => "BEFORE_EPOCH",
        ComparisonPreviousUnavailable::EmptyCalendarPeriod => "EMPTY_CALENDAR_PERIOD",
    });
    Ok(json!({
        "schema_version":1,"definition":OperationsDefinition::CURRENT,"timezone":plan.timezone.name(),"snapshot_ms":plan.snapshot_ms,
        "resources":{"providers":v.resources.providers,"models":v.resources.models,"logical_models":v.resources.logical_models,"rate_cards":v.resources.rate_cards,"user_groups":v.resources.user_groups,"users":v.resources.users,"enabled_users":v.resources.enabled_users},
        "lifetime":{"request_count":v.lifetime.request_count.to_string(),"success_count":v.lifetime.success_count.to_string(),"error_count":v.lifetime.error_count.to_string(),"cancelled_count":v.lifetime.cancelled_count.to_string(),
            "input_sum":v.lifetime.input_sum.to_string(),"known_token_lower_bound":v.lifetime.known_token_lower_bound.to_string(),"cache_read_input_sum":v.lifetime.cache_read_input_sum.to_string(),"output_sum":v.lifetime.output_sum.to_string(),
            "cache_ratio_read_sum":v.lifetime.cache_ratio_read_sum.to_string(),"cache_ratio_input_sum":v.lifetime.cache_ratio_input_sum.to_string(),"cache_ratio_valid_count":v.lifetime.cache_ratio_valid_count.to_string()},
        "include_usage_details":v.usage_details_included,"view":selection.view,"grouping":selection.grouping,"metric":selection.money_metric,"filters":wire_filters(selection.filters),"granularity":v.plan.granularity,
        "current":period(&v.current,&v.plan.current_buckets)?,"previous":previous,
        "comparison":{"comparable":v.comparison.comparable,"reasons":comparison_reasons(&v.comparison)?,
            "previous_unavailable":previous_unavailable,"length_differs":v.comparison.length_differs,
            "adjustments":{"ambiguous_offset_resolved":adjustments.ambiguous_offset_resolved,"nonexistent_time_shifted":adjustments.nonexistent_time_shifted,"end_clamped_to_period":adjustments.end_clamped_to_period,"length_differs":adjustments.length_differs},
            "requests":change(comparison_change(Some(count(current)?),previous_totals.map(count).transpose()?,&v.comparison)),
            "output_tokens":change(comparison_change(complete_output(current),previous_totals.and_then(complete_output),&v.comparison)),
            "known_usd_picos":change(comparison_change(money_value(current,selection.money_metric),previous_totals.and_then(|v|money_value(v,selection.money_metric)),&v.comparison))},
        "models":{"total":v.models.total,"limit":v.models.page.limit,"offset":v.models.page.offset,"order":plan.order,
            "items":v.models.items.iter().map(|r|Ok(json!({"group":group(r.group),"name":r.name,"current":totals(&r.current)?,"previous":r.previous.as_ref().map(totals).transpose()?}))).collect::<Result<Vec<_>,String>>()?},
    }))
}
pub(super) fn options(
    timezone: cyder_domain::statistics::StatisticsTimezone,
    kind: OperationsOptionInput,
    v: &StatisticsOperationsOptionsSnapshot,
) -> Value {
    json!({"schema_version":1,"definition":OperationsDefinition::CURRENT,"timezone":timezone.name(),
        "range":v.range,"kind":kind,"total":v.total,"limit":v.page.limit,"offset":v.page.offset,
        "items":v.items.iter().map(|r|json!({"id":r.id.to_string(),"name":r.name})).collect::<Vec<_>>()})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_quality_wire_retains_bounds_missing_samples_and_parent_scope() {
        let mut metric = QualityMetric::default();
        metric.add(QualitySample::Valid(900)).unwrap();
        metric.add(QualitySample::Missing).unwrap();
        metric.add(QualitySample::NotApplicable).unwrap();
        let encoded = timing(&metric);
        assert_eq!(encoded["sum_ms"], "900");
        assert_eq!(encoded["missing_samples"], "1");
        assert_eq!(encoded["not_applicable_samples"], "1");
        assert_eq!(
            encoded["mean_ms"],
            json!({"numerator":"900","denominator":"1"})
        );
        assert_eq!(encoded["p95"]["unstable"], true);
        assert!(
            encoded["p95"]["lower_ms"].as_u64().unwrap() <= 900
                && encoded["p95"]["upper_ms"].as_u64().unwrap() >= 900
        );
        metric
            .add(QualitySample::Valid(QUALITY_HISTOGRAM_MAX_MS + 1))
            .unwrap();
        assert_eq!(timing(&metric)["p99"]["overflow"], true);
        let empty = StatisticsOperationsTotals {
            totals: StatisticsTotalsV22::empty(OperationsView::Component),
            quality: OperationsQualityTotals::default(),
            invalid_timing_count: 0,
            upstream_429_count: 0,
            upstream_availability_failure_count: 0,
        };
        let encoded = totals(&empty).unwrap();
        assert!(encoded["wallet"].is_null() && encoded["wallet_usd"].is_object());
        assert_eq!(encoded["quality"]["scope"], "PARENT_REQUEST");
        assert!(encoded["quality"]["ttft"]["p95"].is_null());
    }
    #[test]
    fn exact_money_quantities_and_zero_baseline_never_become_floats() {
        let mut m = OperationsMoneyTotals::default();
        m.known_usd_picos = i128::from(i64::MAX) * 2;
        m.source_picos.insert(
            cyder_domain::cost::rate_card::CurrencyCode::parse("USD").unwrap(),
            m.known_usd_picos,
        );
        assert_eq!(money(&m)["known_usd_picos"], m.known_usd_picos.to_string());
        m.affected_requests = 1;
        assert!(money(&m)["usd_value_picos"].is_null());
        assert_eq!(money(&m)["known_usd_picos"], m.known_usd_picos.to_string());
        let c = ComparisonCoverageAssessment {
            comparable: true,
            reasons: Default::default(),
            length_differs: false,
        };
        let encoded = change(comparison_change(Some(u128::MAX), Some(0), &c));
        assert_eq!(encoded["absolute"]["magnitude"], u128::MAX.to_string());
        assert!(encoded["relative"].is_null());
        assert_eq!(encoded["unavailable"], "ZERO_BASELINE");
    }
}
