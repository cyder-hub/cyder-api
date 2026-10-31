//! Exact native summaries; every currency keeps its saved original and USD share.
use super::AdminStatisticsDefinition;
use cyder_database::statistics::{StatisticsOperationsResources, facts::*};
use cyder_domain::statistics::{KnownQuantity, StatisticsRange, operations::*, quality::*, v24::*};
use serde_json::{Value, json};

pub(super) fn filter_mask(f: OperationsFilters) -> u32 {
    [
        f.user_id.is_some(),
        f.api_key_id.is_some(),
        f.provider_id.is_some(),
        f.physical_model_id.is_some(),
        f.primary_model_id.is_some(),
        f.logical_model_id.is_some(),
        f.channel_api.is_some(),
        f.protocol.is_some(),
        f.operation.is_some(),
        f.status.is_some(),
        f.response_mode.is_some(),
        f.source.is_some(),
        f.failure_category.is_some(),
    ]
    .into_iter()
    .enumerate()
    .fold(0, |mask, (bit, set)| mask | (u32::from(set) << bit))
}
fn quantity(v: KnownQuantity) -> Value {
    json!({"known_sum":v.known_sum.to_string(),"known_samples":v.known_samples.to_string(),"unknown_samples":v.unknown_samples.to_string()})
}
fn ratio(v: Option<QualityRatio>) -> Value {
    v.map(|v| json!({"numerator":v.numerator.to_string(),"denominator":v.denominator.to_string()}))
        .unwrap_or(Value::Null)
}
fn summary(v: &StatisticsAdminSummaryV24, view: OperationsView) -> Result<Value, String> {
    let total = v.requests.total().map_err(|e| e.to_string())?;
    let q = v.usage.quantities;
    let amounts = |map: &std::collections::BTreeMap<_, CurrencyAmountV24>| {
        map.iter().map(|(currency,amount)|json!({"currency":currency,"amount_picos":amount.original_picos.to_string(),"usd_amount_picos":amount.usd_picos.to_string()})).collect::<Vec<_>>()
    };
    Ok(json!({
        "requests":{"total":total.to_string(),"success":v.requests.success.to_string(),"error":v.requests.error.to_string(),"cancelled":v.requests.cancelled.to_string()},
        "success_rate":if view==OperationsView::Request && total>0 {json!({"numerator":v.requests.success.to_string(),"denominator":total.to_string()})} else {Value::Null},
        "usage":{"total":quantity(q[0]),"input":quantity(q[1]),"output":quantity(q[2]),"uncached_input":quantity(q[3]),"cache_read_input":quantity(q[4]),"cache_write_input":quantity(q[5]),"input_images":quantity(q[6]),"output_images":quantity(q[7]),
            "cache_ratio":{"read_tokens":v.usage.cache_ratio.read_tokens.to_string(),"total_input_tokens":v.usage.cache_ratio.total_input_tokens.to_string(),"valid_samples":v.usage.cache_ratio.valid_components.to_string()}},
        "money":{"pricing":amounts(&v.money.pricing),"cost":amounts(&v.money.cost),"wallet":amounts(&v.money.wallet)}
    }))
}
fn meta(scope: &StatisticsAdminScopeV24) -> Value {
    let t = &scope.time;
    json!({"definition":AdminStatisticsDefinition::CURRENT,"view":scope.view,"query_complete":true,
        "time":{"selection":t.selection,"timezone":t.timezone,"as_of_ms":t.as_of_ms,"current":t.current,"previous":t.previous,"previous_unavailable":t.previous_unavailable,"granularity":t.granularity,"adjustments":t.adjustments}})
}
fn quantile(v: Option<QualityQuantile>) -> Value {
    v.map(|v|json!({"lower_ms":v.lower_ms.to_string(),"upper_ms":v.upper_ms.map(|n|n.to_string()),"overflow":v.overflow,"sample_count":v.sample_count.to_string(),"rank":v.rank.to_string(),"unstable":v.unstable})).unwrap_or(Value::Null)
}
fn timing(v: &QualityMetric) -> Value {
    let h = v.histogram.snapshot();
    json!({"valid_samples":h.count.to_string(),"missing_samples":v.missing_samples.to_string(),"not_applicable_samples":v.not_applicable_samples.to_string(),"sum_ms":h.sum_ms.to_string(),"min_ms":h.min_ms.map(|n|n.to_string()),"max_ms":h.max_ms.map(|n|n.to_string()),"mean_ms":ratio(v.histogram.mean_ms()),"p95":quantile(v.histogram.quantile(QualityPercentile::P95)),"p99":quantile(v.histogram.quantile(QualityPercentile::P99))})
}
fn rate(v: QualityOutputRate) -> Value {
    json!({"output_tokens":v.output_tokens.to_string(),"interval_ms":v.interval_ms.to_string(),"valid_samples":v.valid_samples.to_string(),"missing_samples":v.missing_samples.to_string(),"not_applicable_samples":v.not_applicable_samples.to_string()})
}
pub(super) fn current(
    scope: &StatisticsAdminScopeV24,
    v: StatisticsAdminCurrentV24,
) -> Result<Value, String> {
    if v.trend.len() != scope.time.current_buckets.len() {
        return Err("current trend bucket mismatch".into());
    }
    let mut result = meta(scope);
    result["summary"] = summary(&v.summary, scope.view)?;
    result["performance"] = if scope.view == OperationsView::Request {
        json!({"total_duration_mean_ms":ratio(v.quality.total_duration.histogram.mean_ms()),"ttft_mean_ms":ratio(v.quality.ttft.histogram.mean_ms()),"generation_output_rate":rate(v.quality.output_rate),"end_to_end_output_rate":rate(v.quality.end_to_end_output_rate)})
    } else {
        Value::Null
    };
    result["trend"] = Value::Array(
        v.trend
            .iter()
            .zip(&scope.time.current_buckets)
            .map(|(v, b)| Ok(json!({"bucket":b,"summary":summary(v,scope.view)?})))
            .collect::<Result<Vec<_>, String>>()?,
    );
    Ok(result)
}
pub(super) fn period(
    scope: &StatisticsAdminScopeV24,
    v: StatisticsAdminSummaryV24,
) -> Result<Value, String> {
    let mut result = meta(scope);
    result["summary"] = summary(&v, scope.view)?;
    Ok(result)
}
pub(super) fn analysis(
    scope: &StatisticsAdminScopeV24,
    v: OperationsQualityTotals,
) -> Result<Value, String> {
    let mut result = meta(scope);
    result["quality"] = json!({"total_duration":timing(&v.total_duration),"first_response":timing(&v.first_response),"ttft":timing(&v.ttft),"generation_output_rate":rate(v.output_rate),"end_to_end_output_rate":rate(v.end_to_end_output_rate)});
    Ok(result)
}
fn group(v: StatisticsGroupV24) -> Value {
    let (kind, id) = match v {
        StatisticsGroupV24::Provider(id) => ("PROVIDER", Some(id)),
        StatisticsGroupV24::Physical(id) => ("PHYSICAL", Some(id)),
        StatisticsGroupV24::Logical(id) => ("LOGICAL", Some(id)),
        StatisticsGroupV24::PhysicalDirect => ("PHYSICAL_DIRECT", None),
        StatisticsGroupV24::Unknown => ("UNKNOWN", None),
    };
    json!({"kind":kind,"id":id.map(|id|id.to_string())})
}
pub(super) fn models(
    scope: &StatisticsAdminScopeV24,
    grouping: StatisticsGroupingV24,
    v: StatisticsAdminModelsV24,
) -> Result<Value, String> {
    let mut result = meta(scope);
    result["grouping"] = json!(grouping);
    result["total"] = json!(v.total.to_string());
    result["page"] = json!({"limit":v.page.limit,"offset":v.page.offset});
    result["items"]=Value::Array(v.rows.iter().map(|r|Ok(json!({"group":group(r.group),"name":r.name,"provider_name":r.provider_name,"enabled":r.enabled,"deleted":r.deleted,"current":summary(&r.current,scope.view)?,"previous":r.previous.as_ref().map(|v|summary(v,scope.view)).transpose()?}))).collect::<Result<Vec<_>,String>>()?);
    Ok(result)
}
pub(super) fn options(
    scope: &StatisticsAdminScopeV24,
    v: FactOperationsOptionsSnapshot,
) -> Result<Value, String> {
    let mut result = meta(scope);
    use cyder_database::statistics::StatisticsOperationsOptionKind as K;
    result["kind"] = json!(match v.kind {
        K::User => "USER",
        K::Key => "KEY",
        K::Provider => "PROVIDER",
        K::Physical => "PHYSICAL",
        K::Primary => "PRIMARY",
        K::Logical => "LOGICAL",
    });
    result["total"] = json!(v.total.to_string());
    result["page"] = json!({"limit":v.page.limit,"offset":v.page.offset});
    result["items"] = json!(
        v.items
            .iter()
            .map(|item| json!({"id":item.id.to_string(),"name":item.name}))
            .collect::<Vec<_>>()
    );
    Ok(result)
}
pub(super) fn overview(v: StatisticsOperationsResources) -> Result<Value, String> {
    Ok(
        json!({"definition":AdminStatisticsDefinition::CURRENT,"query_complete":true,"resources":{"providers":v.providers.to_string(),"models":v.models.to_string(),"logical_models":v.logical_models.to_string(),"rate_cards":v.rate_cards.to_string(),"user_groups":v.user_groups.to_string(),"users":v.users.to_string(),"enabled_users":v.enabled_users.to_string()}}),
    )
}
pub(super) fn home(
    anchor: i64,
    today: Option<StatisticsRange>,
    v: StatisticsAdminSummaryV24,
) -> Result<Value, String> {
    Ok(
        json!({"definition":AdminStatisticsDefinition::CURRENT,"view":"REQUEST","as_of_ms":anchor,"range":today,"scope":if today.is_some(){"TODAY"}else{"RETAINED_HISTORY"},"query_complete":true,"summary":summary(&v,OperationsView::Request)?}),
    )
}
