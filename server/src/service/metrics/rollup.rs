use {
    cyder_database::{
        metrics::{MetricHttpStatusRollupMinute, MetricRequestRollupMinute},
        request_record::RequestRecordParentRow,
    },
    cyder_domain::enums::{
        RequestOperation, RequestRecordStatus, RequestStreamMode, UpstreamProfileType,
    },
    cyder_domain::usage::{
        UsageCompleteness, UsageDetail, UsageFact, UsageFinality, UsageMeter, UsageValue,
    },
};

use super::types::{MetricsScope, MetricsScopeType};

#[derive(Debug, Clone, Default)]
pub struct MetricsRollupDeltas {
    pub request_rollups: Vec<MetricRequestRollupMinute>,
    pub http_status_rollups: Vec<MetricHttpStatusRollupMinute>,
}

pub fn build_rollup_deltas(
    request_record: &RequestRecordParentRow,
    usage_fact: Option<&UsageFact>,
    bucket_seconds: u64,
    now_ms: i64,
) -> MetricsRollupDeltas {
    let bucket_ms = (bucket_seconds.max(1) as i64).saturating_mul(1_000);
    let bucket_start_ms = request_record.received_at.div_euclid(bucket_ms) * bucket_ms;
    let scopes = request_scopes(request_record);
    let request_rollups = scopes
        .iter()
        .map(|scope| {
            request_rollup_delta(request_record, usage_fact, scope, bucket_start_ms, now_ms)
        })
        .collect();
    let http_status_rollups = scopes
        .iter()
        .filter_map(|scope| {
            let http_status = if is_gateway_scope(scope.scope_type) {
                gateway_http_status(request_record)
            } else {
                request_record.upstream_http_status
            }?;
            Some(MetricHttpStatusRollupMinute {
                bucket_start_ms,
                scope_type: scope.scope_type.as_str().to_string(),
                scope_id: scope.scope_id.clone(),
                http_status,
                count: 1,
                created_at: now_ms,
                updated_at: now_ms,
            })
        })
        .collect();
    MetricsRollupDeltas {
        request_rollups,
        http_status_rollups,
    }
}

fn id_scope(scope_type: MetricsScopeType, id: i64, label: Option<String>) -> MetricsScope {
    MetricsScope {
        scope_type,
        scope_id: id.to_string(),
        scope_label: label,
    }
}

fn request_scopes(request_record: &RequestRecordParentRow) -> Vec<MetricsScope> {
    let mut scopes = gateway_scopes(request_record.api_key_id);
    if request_record.operation != RequestOperation::ModelsList
        && request_record.upstream_request_sent_after_ms.is_some()
    {
        scopes.extend(execution_scopes_from_snapshots(
            request_record.provider_id,
            request_record.provider_name.clone(),
            request_record.source_id,
            request_record.source_profile_type,
            request_record.model_id,
            request_record.model_name.clone(),
            request_record.provider_key_id,
            request_record.provider_key_prefix.clone(),
        ));
    }
    scopes
}

fn gateway_scopes(api_key_id: i64) -> Vec<MetricsScope> {
    vec![
        MetricsScope::global(),
        id_scope(MetricsScopeType::ApiKey, api_key_id, None),
    ]
}

#[allow(clippy::too_many_arguments)]
fn execution_scopes_from_snapshots(
    provider_id: Option<i64>,
    provider_name: Option<String>,
    source_id: Option<i64>,
    source_profile_type: Option<UpstreamProfileType>,
    model_id: Option<i64>,
    model_name: Option<String>,
    provider_key_id: Option<i64>,
    provider_key_prefix: Option<String>,
) -> Vec<MetricsScope> {
    let mut scopes = Vec::new();
    if let Some(provider_id) = provider_id {
        scopes.push(id_scope(
            MetricsScopeType::Provider,
            provider_id,
            provider_name.clone(),
        ));
    }
    if let Some(source_id) = source_id {
        scopes.push(id_scope(
            MetricsScopeType::Source,
            source_id,
            source_profile_type.map(upstream_profile_wire_name),
        ));
    }
    if let Some(model_id) = model_id {
        scopes.push(id_scope(
            MetricsScopeType::Model,
            model_id,
            model_name.clone(),
        ));
    }
    if let Some(provider_key_id) = provider_key_id {
        scopes.push(id_scope(
            MetricsScopeType::ProviderApiKey,
            provider_key_id,
            provider_key_prefix,
        ));
    }
    if let (Some(provider_id), Some(model_id)) = (provider_id, model_id) {
        scopes.push(MetricsScope {
            scope_type: MetricsScopeType::ProviderModel,
            scope_id: format!("{provider_id}:{model_id}"),
            scope_label: match (provider_name.as_deref(), model_name.as_deref()) {
                (Some(provider), Some(model)) => Some(format!("{provider} / {model}")),
                _ => None,
            },
        });
    }
    scopes
}

fn upstream_profile_wire_name(profile: UpstreamProfileType) -> String {
    serde_json::to_value(profile)
        .expect("upstream profile type serialization is infallible")
        .as_str()
        .expect("upstream profile type serializes as a string")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::execution_scopes_from_snapshots;
    use {
        crate::service::metrics::types::MetricsScopeType, cyder_domain::enums::UpstreamProfileType,
    };

    #[test]
    fn request_scopes_preserve_provider_and_add_selected_source() {
        let scopes = execution_scopes_from_snapshots(
            Some(2),
            Some("Logical Provider".to_string()),
            Some(3),
            Some(UpstreamProfileType::Openai),
            None,
            None,
            None,
            None,
        );
        assert!(scopes.iter().any(|scope| {
            scope.scope_type == MetricsScopeType::Provider
                && scope.scope_id == "2"
                && scope.scope_label.as_deref() == Some("Logical Provider")
        }));
        assert!(scopes.iter().any(|scope| {
            scope.scope_type == MetricsScopeType::Source
                && scope.scope_id == "3"
                && scope.scope_label.as_deref() == Some("OPENAI")
        }));
    }

    #[test]
    fn request_scopes_use_wire_names_for_compound_profiles() {
        for (profile, expected) in [
            (UpstreamProfileType::OpenaiCompatible, "OPENAI_COMPATIBLE"),
            (UpstreamProfileType::GeminiOpenai, "GEMINI_OPENAI"),
        ] {
            let source_scope = execution_scopes_from_snapshots(
                None,
                None,
                Some(3),
                Some(profile),
                None,
                None,
                None,
                None,
            )
            .into_iter()
            .find(|scope| scope.scope_type == MetricsScopeType::Source)
            .expect("source scope should be present");
            assert_eq!(source_scope.scope_label.as_deref(), Some(expected));
        }
    }
}

fn request_rollup_delta(
    request_record: &RequestRecordParentRow,
    usage_fact: Option<&UsageFact>,
    scope: &MetricsScope,
    bucket_start_ms: i64,
    now_ms: i64,
) -> MetricRequestRollupMinute {
    let meter = |meter| known_sample(usage_fact.map(|fact| fact.meters().get(meter)));
    let detail = |detail| known_sample(usage_fact.map(|fact| fact.details().get(detail)));
    let (token_uncached_input_sum, token_uncached_input_known_count) =
        meter(UsageMeter::TokenUncachedInput);
    let (token_cache_write_sum, token_cache_write_known_count) = meter(UsageMeter::TokenCacheWrite);
    let (token_cache_read_sum, token_cache_read_known_count) = meter(UsageMeter::TokenCacheRead);
    let (token_output_sum, token_output_known_count) = meter(UsageMeter::TokenOutput);
    let (request_meter_sum, request_meter_known_count) = meter(UsageMeter::RequestCount);
    let (image_input_count_sum, image_input_count_known_count) = meter(UsageMeter::ImageInputCount);
    let (image_output_count_sum, image_output_count_known_count) =
        meter(UsageMeter::ImageOutputCount);
    let (reasoning_output_tokens_sum, reasoning_output_tokens_known_count) =
        detail(UsageDetail::ReasoningOutputTokens);
    let (image_input_tokens_sum, image_input_tokens_known_count) =
        detail(UsageDetail::ImageInputTokens);
    let (image_output_tokens_sum, image_output_tokens_known_count) =
        detail(UsageDetail::ImageOutputTokens);
    let token_usage_gap_count = usage_fact
        .and_then(|fact| fact.derived_totals().ok())
        .map_or(0, |totals| i64::from(totals.token_usage_gap));
    let time_to_first_response_body = positive_duration_ms(
        request_record.upstream_request_sent_after_ms,
        request_record.first_response_body_after_ms,
    );
    let ttft = (request_record.stream_mode == RequestStreamMode::Streaming).then(|| {
        positive_duration_ms(
            request_record.upstream_request_sent_after_ms,
            request_record.first_token_after_ms,
        )
    });
    let ttft = ttft.flatten();
    let total_latency = if is_gateway_scope(scope.scope_type) {
        Some(request_record.total_duration_ms)
    } else {
        request_record
            .upstream_request_sent_after_ms
            .map(|sent| request_record.total_duration_ms - sent)
            .filter(|duration| *duration >= 0)
    };
    MetricRequestRollupMinute {
        bucket_start_ms,
        scope_type: scope.scope_type.as_str().to_string(),
        scope_id: scope.scope_id.clone(),
        scope_label: scope.scope_label.clone(),
        request_count: 1,
        success_count: i64::from(matches!(
            request_record.status,
            RequestRecordStatus::Success
        )),
        error_count: i64::from(matches!(request_record.status, RequestRecordStatus::Error)),
        cancelled_count: i64::from(matches!(
            request_record.status,
            RequestRecordStatus::Cancelled
        )),
        time_to_first_response_body_sum_ms: time_to_first_response_body.unwrap_or_default(),
        time_to_first_response_body_count: i64::from(time_to_first_response_body.is_some()),
        ttft_sum_ms: ttft.unwrap_or_default(),
        ttft_count: i64::from(ttft.is_some()),
        total_latency_sum_ms: total_latency.unwrap_or_default(),
        total_latency_count: i64::from(total_latency.is_some()),
        token_uncached_input_sum,
        token_uncached_input_known_count,
        token_cache_write_sum,
        token_cache_write_known_count,
        token_cache_read_sum,
        token_cache_read_known_count,
        token_output_sum,
        token_output_known_count,
        request_meter_sum,
        request_meter_known_count,
        image_input_count_sum,
        image_input_count_known_count,
        image_output_count_sum,
        image_output_count_known_count,
        reasoning_output_tokens_sum,
        reasoning_output_tokens_known_count,
        image_input_tokens_sum,
        image_input_tokens_known_count,
        image_output_tokens_sum,
        image_output_tokens_known_count,
        usage_fact_count: i64::from(usage_fact.is_some()),
        usage_complete_count: i64::from(matches!(
            usage_fact.map(UsageFact::completeness),
            Some(UsageCompleteness::Complete)
        )),
        usage_partial_count: i64::from(matches!(
            usage_fact.map(UsageFact::completeness),
            Some(UsageCompleteness::Partial)
        )),
        usage_non_final_count: i64::from(matches!(
            usage_fact.map(UsageFact::finality),
            Some(UsageFinality::NonFinal)
        )),
        token_usage_gap_count,
        created_at: now_ms,
        updated_at: now_ms,
    }
}

fn known_sample(value: Option<UsageValue>) -> (i64, i64) {
    match value {
        Some(UsageValue::Known { quantity, .. }) => (quantity.get(), 1),
        Some(UsageValue::NotApplicable | UsageValue::Unavailable) | None => (0, 0),
    }
}

fn is_gateway_scope(scope_type: MetricsScopeType) -> bool {
    matches!(
        scope_type,
        MetricsScopeType::Global | MetricsScopeType::ApiKey
    )
}

fn gateway_http_status(request_record: &RequestRecordParentRow) -> Option<i32> {
    match request_record.status {
        RequestRecordStatus::Success => request_record.upstream_http_status.or(Some(200)),
        RequestRecordStatus::Error | RequestRecordStatus::Cancelled => {
            request_record.error_http_status
        }
    }
}

fn positive_duration_ms(start_ms: Option<i64>, end_ms: Option<i64>) -> Option<i64> {
    let duration = end_ms? - start_ms?;
    (duration >= 0).then_some(duration)
}
