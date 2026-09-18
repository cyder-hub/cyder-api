use {
    cyder_database::{
        DbResult,
        metrics::{
            METRIC_BUCKET_MS, MetricHttpStatusRollupMinute, MetricRequestRollupMinute,
            MetricUsageRollupMinute,
        },
        request_record::RequestRecordRow,
    },
    cyder_domain::enums::{RequestOperation, RequestRecordStatus, RequestStreamMode},
    cyder_domain::usage::{
        UsageCompleteness, UsageDetail, UsageFact, UsageFinality, UsageMeter, UsageValue,
    },
};

use super::types::{MetricsScope, MetricsScopeType};

#[derive(Debug, Clone, Default)]
pub struct MetricsRollupDeltas {
    pub request_rollups: Vec<MetricRequestRollupMinute>,
    pub usage_rollups: Vec<MetricUsageRollupMinute>,
    pub http_status_rollups: Vec<MetricHttpStatusRollupMinute>,
}

pub fn build_rollup_deltas(
    request_record: &RequestRecordRow,
    usage_fact: Option<&UsageFact>,
    now_ms: i64,
) -> DbResult<MetricsRollupDeltas> {
    let bucket_start_ms =
        request_record.received_at.div_euclid(METRIC_BUCKET_MS) * METRIC_BUCKET_MS;
    let scopes = request_scopes(request_record);
    let request_rollups = scopes
        .iter()
        .map(|scope| request_rollup_delta(request_record, scope, bucket_start_ms, now_ms))
        .collect::<Vec<_>>();
    let usage_rollups = usage_fact
        .map(|usage| {
            scopes
                .iter()
                .map(|scope| usage_rollup_delta(usage, scope, bucket_start_ms))
                .collect::<DbResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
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
            })
        })
        .collect();
    Ok(MetricsRollupDeltas {
        request_rollups,
        usage_rollups,
        http_status_rollups,
    })
}

fn request_scopes(request: &RequestRecordRow) -> Vec<MetricsScope> {
    let event = (request.received_at, request.record_id());
    let mut scopes = vec![
        MetricsScope::global(),
        historical_scope(
            MetricsScopeType::ApiKey,
            request.api_key.id.to_string(),
            request.api_key.name.clone(),
            event,
        ),
    ];
    if request.operation == RequestOperation::ModelsList
        || request.upstream_request_sent_at.is_none()
    {
        return scopes;
    }
    let Some(target) = request.target.as_ref() else {
        return scopes;
    };
    scopes.push(historical_scope(
        MetricsScopeType::Provider,
        target.provider.id.to_string(),
        target.provider.name.clone(),
        event,
    ));
    scopes.push(historical_scope(
        MetricsScopeType::Model,
        target.model.id.to_string(),
        target.model.public_name.clone(),
        event,
    ));
    if let Some(channel_api) = target.channel_api.as_ref() {
        scopes.push(historical_scope(
            MetricsScopeType::ProviderApi,
            super::types::provider_api_scope_id(target.provider.id, channel_api.identity.api()),
            format!(
                "{} · {}",
                channel_api.identity.api().channel_type.as_str(),
                channel_api.identity.api().api_id.as_str()
            ),
            event,
        ));
    }
    if let Some(credential) = request.provider_credential.as_ref() {
        scopes.push(historical_scope(
            MetricsScopeType::ProviderCredential,
            credential.id.to_string(),
            format!("{}…{}", credential.key_prefix, credential.key_last4),
            event,
        ));
    }
    scopes.push(historical_scope(
        MetricsScopeType::ProviderModel,
        format!("{}:{}", target.provider.id, target.model.id),
        format!("{} / {}", target.provider.name, target.model.public_name),
        event,
    ));
    scopes
}

fn historical_scope(
    scope_type: MetricsScopeType,
    scope_id: String,
    scope_label: String,
    event: (i64, i64),
) -> MetricsScope {
    MetricsScope {
        scope_type,
        scope_id,
        scope_label: Some(scope_label),
        label_received_at: Some(event.0),
        label_request_record_id: Some(event.1),
    }
}

fn request_rollup_delta(
    request: &RequestRecordRow,
    scope: &MetricsScope,
    bucket_start_ms: i64,
    now_ms: i64,
) -> MetricRequestRollupMinute {
    let time_to_first_response_body = positive_duration_ms(
        request.upstream_request_sent_after_ms,
        request.first_response_body_after_ms,
    );
    let ttft = (request.stream_mode == RequestStreamMode::Streaming)
        .then(|| {
            positive_duration_ms(
                request.upstream_request_sent_after_ms,
                request.first_token_after_ms,
            )
        })
        .flatten();
    let total_latency = if is_gateway_scope(scope.scope_type) {
        Some(request.total_duration_ms)
    } else {
        request
            .upstream_request_sent_after_ms
            .and_then(|sent| request.total_duration_ms.checked_sub(sent))
            .filter(|duration| *duration >= 0)
    };
    MetricRequestRollupMinute {
        bucket_start_ms,
        scope_type: scope.scope_type.as_str().to_string(),
        scope_id: scope.scope_id.clone(),
        scope_label: scope.scope_label.clone(),
        label_received_at: scope.label_received_at,
        label_request_record_id: scope.label_request_record_id,
        request_count: 1,
        success_count: i64::from(request.status == RequestRecordStatus::Success),
        error_count: i64::from(request.status == RequestRecordStatus::Error),
        cancelled_count: i64::from(request.status == RequestRecordStatus::Cancelled),
        time_to_first_response_body_sum_ms: time_to_first_response_body.unwrap_or_default(),
        time_to_first_response_body_count: i64::from(time_to_first_response_body.is_some()),
        ttft_sum_ms: ttft.unwrap_or_default(),
        ttft_count: i64::from(ttft.is_some()),
        total_latency_sum_ms: total_latency.unwrap_or_default(),
        total_latency_count: i64::from(total_latency.is_some()),
        created_at: now_ms,
        updated_at: now_ms,
    }
}

fn usage_rollup_delta(
    usage: &UsageFact,
    scope: &MetricsScope,
    bucket_start_ms: i64,
) -> DbResult<MetricUsageRollupMinute> {
    let meter = |meter| known_sample(usage.meters().get(meter));
    let detail = |detail| known_sample(usage.details().get(detail));
    let (token_uncached_input_sum, token_uncached_input_known_count) =
        meter(UsageMeter::TokenUncachedInput);
    let (token_cache_write_sum, token_cache_write_known_count) = meter(UsageMeter::TokenCacheWrite);
    let (token_cache_read_sum, token_cache_read_known_count) = meter(UsageMeter::TokenCacheRead);
    let (token_output_sum, token_output_known_count) = meter(UsageMeter::TokenOutput);
    let (image_input_count_sum, image_input_count_known_count) = meter(UsageMeter::ImageInputCount);
    let (image_output_count_sum, image_output_count_known_count) =
        meter(UsageMeter::ImageOutputCount);
    let (reasoning_output_tokens_sum, reasoning_output_tokens_known_count) =
        detail(UsageDetail::ReasoningOutputTokens);
    let (image_input_tokens_sum, image_input_tokens_known_count) =
        detail(UsageDetail::ImageInputTokens);
    let (image_output_tokens_sum, image_output_tokens_known_count) =
        detail(UsageDetail::ImageOutputTokens);
    let token_usage_gap_count = i64::from(
        usage
            .derived_totals()
            .map_err(|error| {
                cyder_database::error::PersistenceError::DatabaseFatal(Some(format!(
                    "failed to derive metrics Usage totals: {error}"
                )))
            })?
            .token_usage_gap,
    );
    Ok(MetricUsageRollupMinute {
        bucket_start_ms,
        scope_type: scope.scope_type.as_str().to_string(),
        scope_id: scope.scope_id.clone(),
        token_uncached_input_sum,
        token_uncached_input_known_count,
        token_cache_write_sum,
        token_cache_write_known_count,
        token_cache_read_sum,
        token_cache_read_known_count,
        token_output_sum,
        token_output_known_count,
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
        usage_fact_count: 1,
        usage_partial_count: i64::from(usage.completeness() == UsageCompleteness::Partial),
        usage_non_final_count: i64::from(usage.finality() == UsageFinality::NonFinal),
        token_usage_gap_count,
    })
}

fn known_sample(value: UsageValue) -> (i64, i64) {
    match value {
        UsageValue::Known { quantity, .. } => (quantity.get(), 1),
        UsageValue::NotApplicable | UsageValue::Unavailable => (0, 0),
    }
}

fn is_gateway_scope(scope_type: MetricsScopeType) -> bool {
    matches!(
        scope_type,
        MetricsScopeType::Global | MetricsScopeType::ApiKey
    )
}

fn gateway_http_status(request: &RequestRecordRow) -> Option<i32> {
    request
        .downstream_http_status
        .or(request.error_http_status)
        .or_else(|| (request.status == RequestRecordStatus::Success).then_some(200))
}

fn positive_duration_ms(start_ms: Option<i64>, end_ms: Option<i64>) -> Option<i64> {
    end_ms?
        .checked_sub(start_ms?)
        .filter(|duration| *duration >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_bucket_alignment_uses_exact_minutes() {
        assert_eq!(
            61_234_i64.div_euclid(METRIC_BUCKET_MS) * METRIC_BUCKET_MS,
            60_000
        );
        assert_eq!(
            120_000_i64.div_euclid(METRIC_BUCKET_MS) * METRIC_BUCKET_MS,
            120_000
        );
    }
}
