//! Closed operator DTOs with exact amounts/quantities and bounded quantiles.
//! Parent timing is never relabelled as independent tool-component timing.
use super::{OperationsDefinition, OperationsOptionInput, ResolvedOperations, wire_filters};
use cyder_database::statistics::{
    StatisticsOperationsOptionsSnapshot, StatisticsOperationsPeriod, StatisticsOperationsSnapshot,
    StatisticsOperationsTotals, StatisticsProjectionStatus,
};
use cyder_domain::statistics::{
    KnownQuantity, TokenTotals, buckets::StatisticsBucket, comparison::*, operations::*, quality::*,
};
use serde_json::{Value, json};

fn quantity(v: KnownQuantity) -> Value {
    json!({"known_sum":v.known_sum.to_string(),"known_samples":v.known_samples,"unknown_samples":v.unknown_samples})
}
fn tokens(v: TokenTotals) -> Result<Value, String> {
    Ok(json!({
        "uncached_input":quantity(v.uncached_input),"cache_write_input":quantity(v.cache_write_input),
        "cache_read_input":quantity(v.cache_read_input),"output":quantity(v.output),
        "input_known_lower_bound":v.input_known_lower_bound().map_err(|e|e.to_string())?.to_string(),
        "total_known_lower_bound":v.total_known_lower_bound().map_err(|e|e.to_string())?.to_string(),
        "cache_ratio":{"read_tokens":v.cache_ratio.read_tokens.to_string(),"total_input_tokens":v.cache_ratio.total_input_tokens.to_string(),"valid_components":v.cache_ratio.valid_components}
    }))
}
fn gaps(v: OperationsGapCounts) -> Value {
    json!({"unpriced":v.unpriced,"unknown_usage":v.unknown_usage,"missing_fx":v.missing_fx,
        "pending_settlement":v.pending_settlement,"uncertain_settlement":v.uncertain_settlement,
        "pending_projection":v.pending_projection,"unclassified_policy":v.unclassified_policy})
}
fn money(v: &OperationsMoneyTotals) -> Value {
    json!({
        "source_picos":v.source_picos.iter().map(|(c,a)|(c.as_str().to_owned(),Value::String(a.to_string()))).collect::<serde_json::Map<_,_>>(),
        "known_usd_picos":v.known_usd_picos.to_string(),
        "usd_value_picos":(v.affected_requests==0 && v.affected_components==0).then(||v.known_usd_picos.to_string()),
        "known_source_components":v.known_source_components,"known_usd_components":v.known_usd_components,
        "unknown_amount_components":v.unknown_amount_components,"excluded_components":v.excluded_components,
        "affected_requests":v.affected_requests,"affected_components":v.affected_components,
        "request_gaps":gaps(v.request_gaps),"component_gaps":gaps(v.component_gaps),
        "complete":v.affected_requests==0 && v.affected_components==0,
    })
}
fn wallet(v: &OperationsWalletTotals) -> Value {
    json!({
        "currencies":v.currencies.iter().map(|(currency,totals)|(currency.as_str().to_owned(),json!({
            "known_debit_picos":totals.known_debit_picos.to_string(),"known_requests":totals.known_requests,
            "unknown_requests":totals.unknown_requests,"pending_requests":totals.pending_requests,"partial_requests":totals.partial_requests,
        }))).collect::<serde_json::Map<_,_>>(),
        "unknown_requests":v.unknown_requests,"pending_requests":v.pending_requests,"excluded_requests":v.excluded_requests,
    })
}
fn ratio(v: Option<QualityRatio>) -> Value {
    v.map(|v| json!({"numerator":v.numerator.to_string(),"denominator":v.denominator.to_string()}))
        .unwrap_or(Value::Null)
}
fn quantile(v: Option<QualityQuantile>) -> Value {
    v.map(|v| {
        json!({"lower_ms":v.lower_ms,"upper_ms":v.upper_ms,"overflow":v.overflow,
        "sample_count":v.sample_count,"rank":v.rank,"unstable":v.unstable})
    })
    .unwrap_or(Value::Null)
}
fn timing(v: &QualityMetric) -> Value {
    let h = v.histogram.snapshot();
    json!({"valid_samples":h.count,"missing_samples":v.missing_samples,"not_applicable_samples":v.not_applicable_samples,
        "sum_ms":h.sum_ms.to_string(),"min_ms":h.min_ms,"max_ms":h.max_ms,"mean_ms":ratio(v.histogram.mean_ms()),
        "p95":quantile(v.histogram.quantile(QualityPercentile::P95)),"p99":quantile(v.histogram.quantile(QualityPercentile::P99))})
}
fn totals(v: &StatisticsOperationsTotals) -> Result<Value, String> {
    let q = &v.quality;
    let r = v.totals.requests;
    Ok(json!({
        "requests":{"total":r.total().map_err(|e|e.to_string())?,"success":r.success,"error":r.error,"cancelled":r.cancelled},
        "component_count":v.totals.component_count,"tokens":tokens(v.totals.tokens)?,
        "quantities":v.totals.usage.quantities.iter().map(|(key,value)|json!({"key":key,"quantity":quantity(*value)})).collect::<Vec<_>>(),
        "valuation":money(&v.totals.valuation),"cost":money(&v.totals.cost),
        "wallet":v.totals.wallet.as_ref().map(wallet),"wallet_usd":v.wallet_usd.as_ref().map(money),
        "quality":{"scope":"PARENT_REQUEST","definition":OperationsDefinition::CURRENT,
            "total_duration":timing(&q.total_duration),"first_response":timing(&q.first_response),"ttft":timing(&q.ttft),
            "output_rate":{"output_tokens":q.output_rate.output_tokens.to_string(),"interval_ms":q.output_rate.interval_ms.to_string(),
                "valid_samples":q.output_rate.valid_samples,"missing_samples":q.output_rate.missing_samples,"not_applicable_samples":q.output_rate.not_applicable_samples,
                "tokens_per_second":ratio(q.output_rate.tokens_per_second().map_err(|e|e.to_string())?)},
            "invalid_timing_count":v.invalid_timing_count,"upstream_429_count":v.upstream_429_count,
            "upstream_availability_failure_count":v.upstream_availability_failure_count},
    }))
}
fn projection(v: &StatisticsProjectionStatus) -> Value {
    json!({"mode":v.mode(),"rebuild_status":v.rebuild_status,"schema_epoch":v.schema_epoch,
        "pending_count":v.pending_count,"awaiting_usd_count":v.awaiting_usd_count,
        "cursor_received_at":v.cursor_received_at,"cursor_request_record_id":v.cursor_request_record_id.map(|id|id.to_string()),
        "upper_received_at":v.upper_received_at,"upper_request_record_id":v.upper_request_record_id.map(|id|id.to_string()),
        "last_success_at":v.last_success_at,"data_updated_at":v.data_updated_at})
}
fn coverage(v: ComparisonCoverageInput) -> Value {
    let state = match v.state {
        ComparisonProjectionState::Building => "BUILDING",
        ComparisonProjectionState::Lagging => "LAGGING",
        ComparisonProjectionState::Ready => "READY",
    };
    json!({"retained_from_ms":v.retained_from_ms,"projected_from_ms":v.projected_from_ms,"projected_through_ms":v.projected_through_ms,
        "state":state,"definition":v.definition.map(|d|OperationsDefinition{statistics_epoch:d.statistics_epoch,quality_version:d.quality_version,histogram_version:d.histogram_version})})
}
fn period(v: &StatisticsOperationsPeriod, buckets: &[StatisticsBucket]) -> Result<Value, String> {
    if v.trend.len() != buckets.len() {
        return Err("operations trend length mismatch".into());
    }
    Ok(
        json!({"range":v.range,"coverage_complete":v.coverage_complete,"coverage":coverage(v.coverage),"projection":projection(&v.projection),
        "totals":totals(&v.totals)?,"trend":v.trend.iter().zip(buckets).map(|(v,b)|Ok(json!({"bucket":b,"totals":totals(v)?}))).collect::<Result<Vec<_>,String>>()?}),
    )
}
fn group(v: OperationsGroup) -> Value {
    match v {
        OperationsGroup::Physical(id) => json!({"kind":"PHYSICAL","id":id.to_string()}),
        OperationsGroup::Logical(id) => json!({"kind":"LOGICAL","id":id.to_string()}),
        OperationsGroup::PhysicalDirect => json!({"kind":"PHYSICAL_DIRECT","id":null}),
        OperationsGroup::Unknown => json!({"kind":"UNKNOWN","id":null}),
    }
}
fn coverage_reason(v: ComparisonCoverageReason) -> &'static str {
    match v {
        ComparisonCoverageReason::PreviousUnavailable => "PREVIOUS_UNAVAILABLE",
        ComparisonCoverageReason::RetainedHistoryMissing => "RETAINED_HISTORY_MISSING",
        ComparisonCoverageReason::ProjectionMissing => "PROJECTION_MISSING",
        ComparisonCoverageReason::Building => "BUILDING",
        ComparisonCoverageReason::Lagging => "LAGGING",
        ComparisonCoverageReason::DefinitionUnknown => "DEFINITION_UNKNOWN",
        ComparisonCoverageReason::DefinitionMismatch => "DEFINITION_MISMATCH",
    }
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
        OperationsMoneyMetric::WalletDebit => v.wallet_usd.as_ref()?,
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
        "schema_version":1,"definition":OperationsDefinition::CURRENT,"timezone":plan.timezone.name(),"snapshot_ms":plan.snapshot_ms,"snapshot_revision":v.snapshot_revision,
        "resources":{"providers":v.resources.providers,"models":v.resources.models,"users":v.resources.users,"enabled_users":v.resources.enabled_users},
        "lifetime":{"request_count":v.lifetime.request_count,"success_count":v.lifetime.success_count,"error_count":v.lifetime.error_count,"cancelled_count":v.lifetime.cancelled_count,
            "uncached_input_sum":v.lifetime.uncached_input_sum.to_string(),"cache_write_input_sum":v.lifetime.cache_write_input_sum.to_string(),"cache_read_input_sum":v.lifetime.cache_read_input_sum.to_string(),"output_sum":v.lifetime.output_sum.to_string(),
            "cache_ratio_read_sum":v.lifetime.cache_ratio_read_sum.to_string(),"cache_ratio_input_sum":v.lifetime.cache_ratio_input_sum.to_string(),"cache_ratio_valid_count":v.lifetime.cache_ratio_valid_count},
        "view":selection.view,"grouping":selection.grouping,"metric":selection.money_metric,"filters":wire_filters(selection.filters),"granularity":v.plan.granularity,
        "current":period(&v.current,&v.plan.current_buckets)?,"previous":previous,
        "comparison":{"comparable":v.comparison.comparable,"reasons":v.comparison.reasons.iter().copied().map(coverage_reason).collect::<Vec<_>>(),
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
    json!({"schema_version":1,"definition":OperationsDefinition::CURRENT,"timezone":timezone.name(),"snapshot_revision":v.snapshot_revision,
        "projection":projection(&v.projection),"range":v.range,"kind":kind,"total":v.total,"limit":v.page.limit,"offset":v.page.offset,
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
        assert_eq!(encoded["missing_samples"], 1);
        assert_eq!(encoded["not_applicable_samples"], 1);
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
            totals: OperationsTotals::empty(OperationsView::Component),
            quality: OperationsQualityTotals::default(),
            wallet_usd: None,
            invalid_timing_count: 0,
            upstream_429_count: 0,
            upstream_availability_failure_count: 0,
        };
        let encoded = totals(&empty).unwrap();
        assert!(encoded["wallet"].is_null() && encoded["wallet_usd"].is_null());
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
