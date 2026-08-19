use axum::{
    extract::{Path, Query, State},
    routing::get,
};
use serde::{Deserialize, Serialize};

use crate::{
    database::request_record::{
        RequestRecordListFilters, RequestRecordListQuery, RequestRecordListRow,
        RequestRecordRepository, RequestRecordRow,
    },
    schema::enum_def::{
        DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::{
        app_state::{AppState, StateRouter},
        request_evidence::RequestRecordId,
    },
    utils::HttpResult,
};

use super::error::BaseError;

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
struct RequestRecordQueryParams {
    request_id: Option<String>,
    client_request_id: Option<String>,
    api_key_id: Option<i64>,
    provider_id: Option<i64>,
    model_id: Option<i64>,
    source_id: Option<i64>,
    provider_key_id: Option<i64>,
    operation: Option<RequestOperation>,
    status: Option<RequestRecordStatus>,
    stream_mode: Option<RequestStreamMode>,
    downstream_protocol: Option<DownstreamProtocol>,
    upstream_protocol: Option<UpstreamProtocol>,
    terminal_stage: Option<ExecutionStage>,
    visibility: Option<ResponseVisibility>,
    error_code: Option<ProxyErrorCode>,
    received_at_from: Option<i64>,
    received_at_to: Option<i64>,
    total_duration_ms_min: Option<i64>,
    total_duration_ms_max: Option<i64>,
    total_tokens_min: Option<i64>,
    total_tokens_max: Option<i64>,
    estimated_cost_nanos_min: Option<i64>,
    estimated_cost_nanos_max: Option<i64>,
    cursor: Option<String>,
    limit: Option<i64>,
}

impl TryFrom<RequestRecordQueryParams> for RequestRecordListQuery {
    type Error = BaseError;

    fn try_from(value: RequestRecordQueryParams) -> Result<Self, Self::Error> {
        let request_id = value
            .request_id
            .map(|request_id| {
                RequestRecordId::parse(&request_id)
                    .map(|request_id| request_id.as_str().to_string())
                    .map_err(|error| BaseError::ParamInvalid(Some(error.to_string())))
            })
            .transpose()?;
        Ok(Self {
            filters: RequestRecordListFilters {
                request_id,
                client_request_id: value.client_request_id,
                api_key_id: value.api_key_id,
                provider_id: value.provider_id,
                model_id: value.model_id,
                source_id: value.source_id,
                provider_key_id: value.provider_key_id,
                operation: value.operation,
                status: value.status,
                stream_mode: value.stream_mode,
                downstream_protocol: value.downstream_protocol,
                upstream_protocol: value.upstream_protocol,
                terminal_stage: value.terminal_stage,
                visibility: value.visibility,
                error_code: value.error_code,
                received_at_from: value.received_at_from,
                received_at_to: value.received_at_to,
                total_duration_ms_min: value.total_duration_ms_min,
                total_duration_ms_max: value.total_duration_ms_max,
                total_tokens_min: value.total_tokens_min,
                total_tokens_max: value.total_tokens_max,
                estimated_cost_nanos_min: value.estimated_cost_nanos_min,
                estimated_cost_nanos_max: value.estimated_cost_nanos_max,
            },
            cursor: value.cursor,
            limit: value.limit,
        })
    }
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ApiKeySnapshotResponse {
    id: i64,
    name: String,
    key_prefix: String,
    key_last4: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ProviderSnapshotResponse {
    id: i64,
    provider_key: String,
    name: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ModelSnapshotResponse {
    id: i64,
    name: String,
    real_model_name: String,
    model_kind: ModelKind,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ProviderKeySnapshotResponse {
    id: i64,
    key_prefix: String,
    key_last4: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UrlMetadataResponse {
    value: String,
    truncated: bool,
    original_bytes: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct SourceSnapshotResponse {
    id: i64,
    profile_type: UpstreamProfileType,
    base_url: Option<UrlMetadataResponse>,
    upstream_protocol: UpstreamProtocol,
    selection_reason: String,
    provider_key: Option<ProviderKeySnapshotResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct TargetSnapshotResponse {
    provider: ProviderSnapshotResponse,
    model: ModelSnapshotResponse,
    source: Option<SourceSnapshotResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct SourceSnapshotSummaryResponse {
    id: i64,
    profile_type: UpstreamProfileType,
    upstream_protocol: UpstreamProtocol,
    selection_reason: String,
    provider_key: Option<ProviderKeySnapshotResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct TargetSnapshotSummaryResponse {
    provider: ProviderSnapshotResponse,
    model: ModelSnapshotResponse,
    source: Option<SourceSnapshotSummaryResponse>,
}

impl From<TargetSnapshotResponse> for TargetSnapshotSummaryResponse {
    fn from(value: TargetSnapshotResponse) -> Self {
        Self {
            provider: value.provider,
            model: value.model,
            source: value.source.map(|source| SourceSnapshotSummaryResponse {
                id: source.id,
                profile_type: source.profile_type,
                upstream_protocol: source.upstream_protocol,
                selection_reason: source.selection_reason,
                provider_key: source.provider_key,
            }),
        }
    }
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListIdentityResponse {
    request_id: String,
    client_request_id: Option<String>,
    api_key: ApiKeySnapshotResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListRequestResponse {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    requested_model_name: Option<String>,
    base_requested_model_name: Option<String>,
    resolved_patch_suffix: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListOutcomeResponse {
    status: RequestRecordStatus,
    terminal_stage: ExecutionStage,
    visibility: ResponseVisibility,
    error_code: Option<String>,
    error_http_status: Option<i32>,
    upstream_http_status: Option<i32>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListTimingResponse {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageHeadlineResponse {
    total_tokens: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct CostHeadlineResponse {
    estimated_cost_nanos: i64,
    estimated_cost_currency: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListItemResponse {
    identity: RequestRecordListIdentityResponse,
    request: RequestRecordListRequestResponse,
    target: Option<TargetSnapshotSummaryResponse>,
    outcome: RequestRecordListOutcomeResponse,
    timing: RequestRecordListTimingResponse,
    usage_summary: Option<UsageHeadlineResponse>,
    cost_summary: Option<CostHeadlineResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListResponse {
    items: Vec<RequestRecordListItemResponse>,
    next_cursor: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordIdentityResponse {
    request_id: String,
    client_request_id: Option<String>,
    api_key: ApiKeySnapshotResponse,
    client_ip: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordRequestResponse {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: String,
    downstream_request_url: Option<UrlMetadataResponse>,
    requested_model_name: Option<String>,
    base_requested_model_name: Option<String>,
    resolved_patch_suffix: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordUpstreamResponse {
    upstream_method: Option<String>,
    upstream_request_url: Option<UrlMetadataResponse>,
    upstream_http_status: Option<i32>,
}

#[derive(Debug, PartialEq, Eq)]
struct RequestRecordErrorFields {
    code: String,
    http_status: i32,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<i64>,
    summary: String,
    summary_truncated: bool,
    summary_original_bytes: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordOutcomeResponse {
    status: RequestRecordStatus,
    terminal_stage: ExecutionStage,
    visibility: ResponseVisibility,
    error_code: Option<String>,
    error_http_status: Option<i32>,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<i64>,
    error_summary: Option<String>,
    error_summary_truncated: Option<bool>,
    error_summary_original_bytes: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordTimingResponse {
    received_at: i64,
    completed_at: i64,
    persisted_at: i64,
    total_duration_ms: i64,
    upstream_request_sent_after_ms: Option<i64>,
    upstream_response_headers_after_ms: Option<i64>,
    upstream_first_body_chunk_after_ms: Option<i64>,
    first_response_body_after_ms: Option<i64>,
    first_token_after_ms: Option<i64>,
    max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageSummaryResponse {
    total_input_tokens: i64,
    total_output_tokens: i64,
    input_text_tokens: i64,
    output_text_tokens: i64,
    input_image_tokens: i64,
    output_image_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    reasoning_tokens: i64,
    total_tokens: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct CostSummaryResponse {
    estimated_cost_nanos: i64,
    estimated_cost_currency: String,
    cost_catalog_id: i64,
    cost_catalog_version_id: i64,
    snapshot: serde_json::Value,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordDetailResponse {
    identity: RequestRecordIdentityResponse,
    request: RequestRecordRequestResponse,
    target: Option<TargetSnapshotResponse>,
    upstream: Option<RequestRecordUpstreamResponse>,
    outcome: RequestRecordOutcomeResponse,
    timing: RequestRecordTimingResponse,
    usage_summary: Option<UsageSummaryResponse>,
    cost_summary: Option<CostSummaryResponse>,
}

impl TryFrom<RequestRecordListRow> for RequestRecordListItemResponse {
    type Error = BaseError;

    fn try_from(row: RequestRecordListRow) -> Result<Self, Self::Error> {
        Ok(Self {
            identity: RequestRecordListIdentityResponse {
                request_id: row.request_id,
                client_request_id: row.client_request_id,
                api_key: ApiKeySnapshotResponse {
                    id: row.api_key_id,
                    name: row.api_key_name,
                    key_prefix: row.api_key_prefix,
                    key_last4: row.api_key_last4,
                },
            },
            request: RequestRecordListRequestResponse {
                operation: row.operation,
                downstream_protocol: row.downstream_protocol,
                stream_mode: row.stream_mode,
                requested_model_name: row.requested_model_name,
                base_requested_model_name: row.base_requested_model_name,
                resolved_patch_suffix: row.resolved_patch_suffix,
            },
            target: target_response(
                row.provider_id,
                row.provider_key,
                row.provider_name,
                row.model_id,
                row.model_name,
                row.real_model_name,
                row.model_kind,
                row.source_id,
                row.source_profile_type,
                None,
                None,
                None,
                row.upstream_protocol,
                row.source_selection_reason,
                row.provider_key_id,
                row.provider_key_prefix,
                row.provider_key_last4,
            )?
            .map(Into::into),
            outcome: RequestRecordListOutcomeResponse {
                status: row.status,
                terminal_stage: row.terminal_stage,
                visibility: row.visibility,
                error_code: row.error_code,
                error_http_status: row.error_http_status,
                upstream_http_status: row.upstream_http_status,
            },
            timing: RequestRecordListTimingResponse {
                received_at: row.received_at,
                completed_at: row.completed_at,
                total_duration_ms: row.total_duration_ms,
            },
            usage_summary: row
                .total_tokens
                .map(|total_tokens| UsageHeadlineResponse { total_tokens }),
            cost_summary: optional_cost_headline(
                row.estimated_cost_nanos,
                row.estimated_cost_currency,
            )?,
        })
    }
}

impl TryFrom<RequestRecordRow> for RequestRecordDetailResponse {
    type Error = BaseError;

    fn try_from(row: RequestRecordRow) -> Result<Self, Self::Error> {
        let usage_summary = optional_usage_summary(&row)?;
        let cost_summary = optional_cost_summary(
            row.estimated_cost_nanos,
            row.estimated_cost_currency,
            row.cost_catalog_id,
            row.cost_catalog_version_id,
            row.cost_snapshot_json,
        )?;
        let target = target_response(
            row.provider_id,
            row.provider_key,
            row.provider_name,
            row.model_id,
            row.model_name,
            row.real_model_name,
            row.model_kind,
            row.source_id,
            row.source_profile_type,
            row.source_base_url,
            row.source_base_url_truncated,
            row.source_base_url_original_bytes,
            row.upstream_protocol,
            row.source_selection_reason,
            row.provider_key_id,
            row.provider_key_prefix,
            row.provider_key_last4,
        )?;
        let request_url = optional_url(
            row.downstream_request_url,
            row.downstream_request_url_truncated,
            row.downstream_request_url_original_bytes,
            "downstream_request_url",
        )?;
        let upstream_url = optional_url(
            row.upstream_request_url,
            row.upstream_request_url_truncated,
            row.upstream_request_url_original_bytes,
            "upstream_request_url",
        )?;
        let upstream = if row.upstream_method.is_none()
            && upstream_url.is_none()
            && row.upstream_http_status.is_none()
        {
            None
        } else {
            Some(RequestRecordUpstreamResponse {
                upstream_method: row.upstream_method,
                upstream_request_url: upstream_url,
                upstream_http_status: row.upstream_http_status,
            })
        };
        let error = optional_error(
            row.error_code,
            row.error_http_status,
            row.timeout_phase,
            row.retry_after_seconds,
            row.error_summary,
            row.error_summary_truncated,
            row.error_summary_original_bytes,
        )?;
        let (
            error_code,
            error_http_status,
            timeout_phase,
            retry_after_seconds,
            error_summary,
            error_summary_truncated,
            error_summary_original_bytes,
        ) = match error {
            None => (None, None, None, None, None, None, None),
            Some(error) => (
                Some(error.code),
                Some(error.http_status),
                error.timeout_phase,
                error.retry_after_seconds,
                Some(error.summary),
                Some(error.summary_truncated),
                Some(error.summary_original_bytes),
            ),
        };
        Ok(Self {
            identity: RequestRecordIdentityResponse {
                request_id: row.request_id,
                client_request_id: row.client_request_id,
                api_key: ApiKeySnapshotResponse {
                    id: row.api_key_id,
                    name: row.api_key_name,
                    key_prefix: row.api_key_prefix,
                    key_last4: row.api_key_last4,
                },
                client_ip: row.client_ip,
            },
            request: RequestRecordRequestResponse {
                operation: row.operation,
                downstream_protocol: row.downstream_protocol,
                stream_mode: row.stream_mode,
                downstream_method: row.downstream_method,
                downstream_request_url: request_url,
                requested_model_name: row.requested_model_name,
                base_requested_model_name: row.base_requested_model_name,
                resolved_patch_suffix: row.resolved_patch_suffix,
            },
            target,
            upstream,
            outcome: RequestRecordOutcomeResponse {
                status: row.status,
                terminal_stage: row.terminal_stage,
                visibility: row.visibility,
                error_code,
                error_http_status,
                timeout_phase,
                retry_after_seconds,
                error_summary,
                error_summary_truncated,
                error_summary_original_bytes,
            },
            timing: RequestRecordTimingResponse {
                received_at: row.received_at,
                completed_at: row.completed_at,
                persisted_at: row.persisted_at,
                total_duration_ms: row.total_duration_ms,
                upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
                upstream_response_headers_after_ms: row.upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms: row.upstream_first_body_chunk_after_ms,
                first_response_body_after_ms: row.first_response_body_after_ms,
                first_token_after_ms: row.first_token_after_ms,
                max_upstream_response_idle_ms: row.max_upstream_response_idle_ms,
            },
            usage_summary,
            cost_summary,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn target_response(
    provider_id: Option<i64>,
    provider_key: Option<String>,
    provider_name: Option<String>,
    model_id: Option<i64>,
    model_name: Option<String>,
    real_model_name: Option<String>,
    model_kind: Option<ModelKind>,
    source_id: Option<i64>,
    source_profile_type: Option<UpstreamProfileType>,
    source_base_url: Option<String>,
    source_base_url_truncated: Option<bool>,
    source_base_url_original_bytes: Option<i64>,
    upstream_protocol: Option<UpstreamProtocol>,
    source_selection_reason: Option<String>,
    provider_key_id: Option<i64>,
    provider_key_prefix: Option<String>,
    provider_key_last4: Option<String>,
) -> Result<Option<TargetSnapshotResponse>, BaseError> {
    let provider = required_group(
        (provider_id, provider_key, provider_name),
        "provider snapshot",
        |(id, provider_key, name)| ProviderSnapshotResponse {
            id,
            provider_key,
            name,
        },
    )?;
    let model = required_group(
        (model_id, model_name, real_model_name, model_kind),
        "model snapshot",
        |(id, name, real_model_name, model_kind)| ModelSnapshotResponse {
            id,
            name,
            real_model_name,
            model_kind,
        },
    )?;
    let provider_key = required_group(
        (provider_key_id, provider_key_prefix, provider_key_last4),
        "provider key snapshot",
        |(id, key_prefix, key_last4)| ProviderKeySnapshotResponse {
            id,
            key_prefix,
            key_last4,
        },
    )?;
    let source_url = optional_url(
        source_base_url,
        source_base_url_truncated,
        source_base_url_original_bytes,
        "source_base_url",
    )?;
    let source = match (
        source_id,
        source_profile_type,
        upstream_protocol,
        source_selection_reason,
    ) {
        (None, None, None, None) if source_url.is_none() && provider_key.is_none() => None,
        (Some(id), Some(profile_type), Some(upstream_protocol), Some(selection_reason)) => {
            Some(SourceSnapshotResponse {
                id,
                profile_type,
                base_url: source_url,
                upstream_protocol,
                selection_reason,
                provider_key,
            })
        }
        _ => return Err(inconsistent_record("source snapshot")),
    };

    match (provider, model) {
        (None, None) if source.is_none() => Ok(None),
        (Some(provider), Some(model)) => Ok(Some(TargetSnapshotResponse {
            provider,
            model,
            source,
        })),
        _ => Err(inconsistent_record("target snapshot")),
    }
}

trait OptionalGroup<T> {
    fn into_group(self) -> Result<Option<T>, ()>;
}

impl<A, B> OptionalGroup<(A, B)> for (Option<A>, Option<B>) {
    fn into_group(self) -> Result<Option<(A, B)>, ()> {
        match self {
            (None, None) => Ok(None),
            (Some(a), Some(b)) => Ok(Some((a, b))),
            _ => Err(()),
        }
    }
}

impl<A, B, C> OptionalGroup<(A, B, C)> for (Option<A>, Option<B>, Option<C>) {
    fn into_group(self) -> Result<Option<(A, B, C)>, ()> {
        match self {
            (None, None, None) => Ok(None),
            (Some(a), Some(b), Some(c)) => Ok(Some((a, b, c))),
            _ => Err(()),
        }
    }
}

impl<A, B, C, D> OptionalGroup<(A, B, C, D)> for (Option<A>, Option<B>, Option<C>, Option<D>) {
    fn into_group(self) -> Result<Option<(A, B, C, D)>, ()> {
        match self {
            (None, None, None, None) => Ok(None),
            (Some(a), Some(b), Some(c), Some(d)) => Ok(Some((a, b, c, d))),
            _ => Err(()),
        }
    }
}

fn required_group<G, T, R>(
    group: G,
    name: &'static str,
    map: impl FnOnce(T) -> R,
) -> Result<Option<R>, BaseError>
where
    G: OptionalGroup<T>,
{
    group
        .into_group()
        .map(|value| value.map(map))
        .map_err(|()| inconsistent_record(name))
}

fn optional_url(
    value: Option<String>,
    truncated: Option<bool>,
    original_bytes: Option<i64>,
    name: &'static str,
) -> Result<Option<UrlMetadataResponse>, BaseError> {
    required_group(
        (value, truncated, original_bytes),
        name,
        |(value, truncated, original_bytes)| UrlMetadataResponse {
            value,
            truncated,
            original_bytes,
        },
    )
}

fn optional_cost_headline(
    estimated_cost_nanos: Option<i64>,
    estimated_cost_currency: Option<String>,
) -> Result<Option<CostHeadlineResponse>, BaseError> {
    required_group(
        (estimated_cost_nanos, estimated_cost_currency),
        "cost headline",
        |(estimated_cost_nanos, estimated_cost_currency)| CostHeadlineResponse {
            estimated_cost_nanos,
            estimated_cost_currency,
        },
    )
}

fn optional_error(
    code: Option<String>,
    http_status: Option<i32>,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<i64>,
    summary: Option<String>,
    summary_truncated: Option<bool>,
    summary_original_bytes: Option<i64>,
) -> Result<Option<RequestRecordErrorFields>, BaseError> {
    match (
        code,
        http_status,
        summary,
        summary_truncated,
        summary_original_bytes,
    ) {
        (None, None, None, None, None)
            if timeout_phase.is_none() && retry_after_seconds.is_none() =>
        {
            Ok(None)
        }
        (
            Some(code),
            Some(http_status),
            Some(summary),
            Some(summary_truncated),
            Some(summary_original_bytes),
        ) => Ok(Some(RequestRecordErrorFields {
            code,
            http_status,
            timeout_phase,
            retry_after_seconds,
            summary,
            summary_truncated,
            summary_original_bytes,
        })),
        _ => Err(inconsistent_record("error summary")),
    }
}

fn optional_usage_summary(
    row: &RequestRecordRow,
) -> Result<Option<UsageSummaryResponse>, BaseError> {
    match (
        row.total_input_tokens,
        row.total_output_tokens,
        row.input_text_tokens,
        row.output_text_tokens,
        row.input_image_tokens,
        row.output_image_tokens,
        row.cache_read_tokens,
        row.cache_write_tokens,
        row.reasoning_tokens,
        row.total_tokens,
    ) {
        (None, None, None, None, None, None, None, None, None, None) => Ok(None),
        (
            Some(total_input_tokens),
            Some(total_output_tokens),
            Some(input_text_tokens),
            Some(output_text_tokens),
            Some(input_image_tokens),
            Some(output_image_tokens),
            Some(cache_read_tokens),
            Some(cache_write_tokens),
            Some(reasoning_tokens),
            Some(total_tokens),
        ) => Ok(Some(UsageSummaryResponse {
            total_input_tokens,
            total_output_tokens,
            input_text_tokens,
            output_text_tokens,
            input_image_tokens,
            output_image_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
            total_tokens,
        })),
        _ => Err(inconsistent_record("usage summary")),
    }
}

fn optional_cost_summary(
    estimated_cost_nanos: Option<i64>,
    estimated_cost_currency: Option<String>,
    cost_catalog_id: Option<i64>,
    cost_catalog_version_id: Option<i64>,
    snapshot: Option<String>,
) -> Result<Option<CostSummaryResponse>, BaseError> {
    match (
        estimated_cost_nanos,
        estimated_cost_currency,
        cost_catalog_id,
        cost_catalog_version_id,
        snapshot,
    ) {
        (None, None, None, None, None) => Ok(None),
        (
            Some(estimated_cost_nanos),
            Some(estimated_cost_currency),
            Some(cost_catalog_id),
            Some(cost_catalog_version_id),
            Some(snapshot),
        ) => Ok(Some(CostSummaryResponse {
            estimated_cost_nanos,
            estimated_cost_currency,
            cost_catalog_id,
            cost_catalog_version_id,
            snapshot: serde_json::from_str(&snapshot).map_err(|error| {
                BaseError::InternalServerError(Some(format!(
                    "RequestRecord cost snapshot is invalid: {error}"
                )))
            })?,
        })),
        _ => Err(inconsistent_record("cost summary")),
    }
}

fn inconsistent_record(group: &'static str) -> BaseError {
    BaseError::InternalServerError(Some(format!(
        "RequestRecord contains an incomplete {group}"
    )))
}

async fn list_request_records(
    State(app_state): State<std::sync::Arc<AppState>>,
    Query(params): Query<RequestRecordQueryParams>,
) -> Result<HttpResult<RequestRecordListResponse>, BaseError> {
    let page = RequestRecordRepository::list(&app_state.database, params.try_into()?).await?;
    let items = page
        .items
        .into_iter()
        .map(RequestRecordListItemResponse::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(HttpResult::new(RequestRecordListResponse {
        items,
        next_cursor: page.next_cursor,
    }))
}

async fn get_request_record(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
) -> Result<HttpResult<RequestRecordDetailResponse>, BaseError> {
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| BaseError::ParamInvalid(Some(error.to_string())))?;
    let row = RequestRecordRepository::get_by_request_id(&app_state.database, request_id.as_str())
        .await?;
    Ok(HttpResult::new(row.try_into()?))
}

pub fn create_request_record_router() -> StateRouter {
    StateRouter::new()
        .route("/request-records", get(list_request_records))
        .route("/request-records/{request_id}", get(get_request_record))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::{RequestRecordListQuery, RequestRecordQueryParams, create_request_record_router};
    use crate::{
        database::{
            TestDatabase,
            request_record::{
                RequestRecordRepository, models_list_record_fixture, parse_error_record_fixture,
                success_record_fixture,
            },
        },
        schema::enum_def::{
            DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
            RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
        },
        service::app_state::{AppState, create_test_app_state},
    };

    async fn send(app_state: &Arc<AppState>, uri: &str) -> axum::response::Response {
        create_request_record_router()
            .with_state(Arc::clone(app_state))
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await
            .expect("request record router should respond")
    }

    async fn json_body(response: axum::response::Response) -> Value {
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body should read");
        serde_json::from_slice(&body).expect("response should be JSON")
    }

    #[test]
    fn query_params_map_every_typed_filter_and_reject_retired_shapes() {
        let params: RequestRecordQueryParams = serde_json::from_value(json!({
            "request_id": "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
            "client_request_id": "client-id",
            "api_key_id": 1,
            "provider_id": 2,
            "model_id": 3,
            "source_id": 4,
            "provider_key_id": 5,
            "operation": "GENERATION",
            "status": "ERROR",
            "stream_mode": "STREAMING",
            "downstream_protocol": "RESPONSES",
            "upstream_protocol": "ANTHROPIC",
            "terminal_stage": "upstream_response",
            "visibility": "body_started",
            "error_code": "upstream_service_error",
            "received_at_from": 10,
            "received_at_to": 20,
            "total_duration_ms_min": 30,
            "total_duration_ms_max": 40,
            "total_tokens_min": 50,
            "total_tokens_max": 60,
            "estimated_cost_nanos_min": 70,
            "estimated_cost_nanos_max": 80,
            "cursor": "opaque",
            "limit": 90
        }))
        .expect("typed request record query should deserialize");
        let query = RequestRecordListQuery::try_from(params).expect("query should map");
        let filters = query.filters;
        assert_eq!(
            filters.request_id.as_deref(),
            Some("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")
        );
        assert_eq!(filters.client_request_id.as_deref(), Some("client-id"));
        assert_eq!(filters.api_key_id, Some(1));
        assert_eq!(filters.provider_id, Some(2));
        assert_eq!(filters.model_id, Some(3));
        assert_eq!(filters.source_id, Some(4));
        assert_eq!(filters.provider_key_id, Some(5));
        assert_eq!(filters.operation, Some(RequestOperation::Generation));
        assert_eq!(filters.status, Some(RequestRecordStatus::Error));
        assert_eq!(filters.stream_mode, Some(RequestStreamMode::Streaming));
        assert_eq!(
            filters.downstream_protocol,
            Some(DownstreamProtocol::Responses)
        );
        assert_eq!(filters.upstream_protocol, Some(UpstreamProtocol::Anthropic));
        assert_eq!(
            filters.terminal_stage,
            Some(ExecutionStage::UpstreamResponse)
        );
        assert_eq!(filters.visibility, Some(ResponseVisibility::BodyStarted));
        assert_eq!(
            filters.error_code,
            Some(ProxyErrorCode::UpstreamServiceError)
        );
        assert_eq!(
            (filters.received_at_from, filters.received_at_to),
            (Some(10), Some(20))
        );
        assert_eq!(
            (filters.total_duration_ms_min, filters.total_duration_ms_max),
            (Some(30), Some(40))
        );
        assert_eq!(
            (filters.total_tokens_min, filters.total_tokens_max),
            (Some(50), Some(60))
        );
        assert_eq!(
            (
                filters.estimated_cost_nanos_min,
                filters.estimated_cost_nanos_max
            ),
            (Some(70), Some(80))
        );
        assert_eq!(query.cursor.as_deref(), Some("opaque"));
        assert_eq!(query.limit, Some(90));

        for retired in [
            json!({"page": 1}),
            json!({"page_size": 50}),
            json!({"search": "request"}),
            json!({"unknown": true}),
        ] {
            assert!(serde_json::from_value::<RequestRecordQueryParams>(retired).is_err());
        }
        let invalid_request_id: RequestRecordQueryParams =
            serde_json::from_value(json!({"request_id": "not-a-uuid"})).unwrap();
        assert!(RequestRecordListQuery::try_from(invalid_request_id).is_err());
    }

    #[tokio::test]
    async fn http_list_uses_stable_keyset_and_excludes_detail_only_fields() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-list.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let received_at = 1_700_000_000_000;
        for request_id in [
            "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
            "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
            "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
        ] {
            RequestRecordRepository::insert(
                &app_state.database,
                &success_record_fixture(request_id, received_at),
            )
            .await
            .expect("controller fixture should insert");
        }

        let first = send(&app_state, "/request-records?limit=2").await;
        assert_eq!(first.status(), StatusCode::OK);
        let first = json_body(first).await;
        assert_eq!(first["code"], 0);
        assert!(first["data"].get("total").is_none());
        assert!(first["data"].get("page").is_none());
        assert!(first["data"].get("page_size").is_none());
        assert!(first["data"].get("list").is_none());
        assert_eq!(first["data"]["items"].as_array().unwrap().len(), 2);
        let cursor = first["data"]["next_cursor"]
            .as_str()
            .expect("first page should have cursor");
        let item = &first["data"]["items"][0];
        assert!(item.get("id").is_none());
        assert!(item.get("record_id").is_none());
        assert!(item["request"].get("downstream_request_url").is_none());
        assert!(item["target"]["source"].get("base_url").is_none());
        assert!(item["timing"].get("persisted_at").is_none());
        assert!(
            item["timing"]
                .get("upstream_request_sent_after_ms")
                .is_none()
        );
        assert!(item["outcome"].get("error_summary").is_none());
        assert!(item["cost_summary"].get("snapshot").is_none());

        assert_eq!(
            send(
                &app_state,
                &format!("/request-records?limit=2&cursor={cursor}&status=ERROR"),
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(&app_state, "/request-records?cursor=not-base64")
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );

        let second = send(
            &app_state,
            &format!("/request-records?limit=2&cursor={cursor}"),
        )
        .await;
        assert_eq!(second.status(), StatusCode::OK);
        let second = json_body(second).await;
        assert_eq!(second["data"]["items"].as_array().unwrap().len(), 1);
        assert!(second["data"]["next_cursor"].is_null());
        let ids = first["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .chain(second["data"]["items"].as_array().unwrap())
            .map(|item| item["identity"]["request_id"].as_str().unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 3);

        for uri in [
            "/request-records?limit=0",
            "/request-records?limit=201",
            "/request-records?search=retired",
        ] {
            assert_eq!(
                send(&app_state, uri).await.status(),
                StatusCode::BAD_REQUEST
            );
        }
    }

    #[tokio::test]
    async fn http_detail_is_nested_uses_public_id_and_legacy_routes_are_absent() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-detail.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
        RequestRecordRepository::insert(
            &app_state.database,
            &success_record_fixture(request_id, 1_700_000_000_500),
        )
        .await
        .expect("detail fixture should insert");

        let detail = send(&app_state, &format!("/request-records/{request_id}")).await;
        assert_eq!(detail.status(), StatusCode::OK);
        let detail = json_body(detail).await;
        let data = &detail["data"];
        assert_eq!(
            data.as_object()
                .expect("detail should be an object")
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>(),
            std::collections::BTreeSet::from([
                "cost_summary".to_string(),
                "identity".to_string(),
                "outcome".to_string(),
                "request".to_string(),
                "target".to_string(),
                "timing".to_string(),
                "upstream".to_string(),
                "usage_summary".to_string(),
            ])
        );
        assert_eq!(data["identity"]["request_id"], request_id);
        assert!(data["identity"].get("record_id").is_none());
        assert!(data["identity"].get("id").is_none());
        assert_eq!(
            data["request"]["downstream_request_url"]["truncated"],
            false
        );
        assert!(
            data["request"]["downstream_request_url"]["value"]
                .as_str()
                .unwrap()
                .contains("%5BREDACTED%5D")
        );
        assert_eq!(data["target"]["provider"]["id"], 201);
        assert_eq!(data["target"]["source"]["provider_key"]["id"], 501);
        assert_eq!(data["timing"]["total_duration_ms"], 50);
        assert_eq!(data["usage_summary"]["total_tokens"], 35);
        assert_eq!(data["cost_summary"]["estimated_cost_nanos"], 500);
        assert_eq!(data["cost_summary"]["snapshot"]["schema_version"], 1);

        let models_request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
        RequestRecordRepository::insert(
            &app_state.database,
            &models_list_record_fixture(models_request_id, 1_700_000_000_800),
        )
        .await
        .expect("Models List detail fixture should insert");
        let models = send(&app_state, &format!("/request-records/{models_request_id}")).await;
        assert_eq!(models.status(), StatusCode::OK);
        let models = json_body(models).await;
        assert_eq!(models["data"]["request"]["operation"], "MODELS_LIST");
        assert!(models["data"]["target"].is_null());
        assert!(models["data"]["upstream"].is_null());
        assert!(models["data"]["usage_summary"].is_null());
        assert!(models["data"]["cost_summary"].is_null());
        assert!(models["data"]["timing"]["upstream_request_sent_after_ms"].is_null());

        let error_request_id = "9f1cc9e5-12f7-45eb-a020-71a0b742fef9";
        RequestRecordRepository::insert(
            &app_state.database,
            &parse_error_record_fixture(error_request_id, 1_700_000_000_900),
        )
        .await
        .expect("error detail fixture should insert");
        let error = send(&app_state, &format!("/request-records/{error_request_id}")).await;
        assert_eq!(error.status(), StatusCode::OK);
        let error = json_body(error).await;
        assert_eq!(error["data"]["outcome"]["status"], "ERROR");
        assert_eq!(
            error["data"]["outcome"]["error_code"],
            "invalid_request_error"
        );
        assert_eq!(error["data"]["outcome"]["error_http_status"], 400);
        assert_eq!(
            error["data"]["outcome"]["error_summary"],
            "The request body is invalid."
        );
        assert!(error["data"]["target"].is_null());
        assert!(error["data"]["upstream"].is_null());

        assert_eq!(
            send(&app_state, "/request-records/not-a-uuid")
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(
                &app_state,
                "/request-records/6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        for legacy in ["/request_log/list", "/request_log/1"] {
            assert_eq!(
                send(&app_state, legacy).await.status(),
                StatusCode::NOT_FOUND
            );
        }
    }
}
