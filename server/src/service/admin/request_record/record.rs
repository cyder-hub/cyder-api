use serde::Serialize;

use {
    cyder_database::request_record::{RequestRecordListRow, RequestRecordRow},
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    cyder_domain::logical_model::RequestedModelIdentity,
    cyder_domain::request_evidence::LogicalModelSnapshot,
    cyder_domain::usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
        UsageFinality, UsageMeter, UsageValue,
    },
};

use super::RequestRecordReadError;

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
struct LogicalModelSnapshotResponse {
    id: i64,
    name_snapshot: String,
    revision: i64,
    exists: bool,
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
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListOutcomeResponse {
    status: RequestRecordStatus,
    terminal_stage: ExecutionStage,
    visibility: ResponseVisibility,
    error_code: Option<String>,
    error_http_status: Option<i32>,
    upstream_http_status: Option<i32>,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListTimingResponse {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListUsageResponse {
    fact_present: bool,
    billability: Option<UsageBillability>,
    completeness: Option<UsageCompleteness>,
    finality: Option<UsageFinality>,
    observed_total_tokens: Option<i64>,
    known_token_lower_bound: Option<i64>,
    token_usage_gap: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(super) struct RequestRecordListItemResponse {
    identity: RequestRecordListIdentityResponse,
    request: RequestRecordListRequestResponse,
    requested_model: RequestedModelIdentity,
    logical_model: Option<LogicalModelSnapshotResponse>,
    target: Option<TargetSnapshotSummaryResponse>,
    outcome: RequestRecordListOutcomeResponse,
    timing: RequestRecordListTimingResponse,
    usage: RequestRecordListUsageResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordListView {
    pub(super) items: Vec<RequestRecordListItemResponse>,
    pub(super) next_cursor: Option<String>,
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
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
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
struct UsageEvidenceResponse {
    quantity: Option<i64>,
    source: UsageEvidenceSource,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageMetersResponse {
    token_uncached_input: Option<UsageEvidenceResponse>,
    token_cache_write: Option<UsageEvidenceResponse>,
    token_cache_read: Option<UsageEvidenceResponse>,
    token_output: Option<UsageEvidenceResponse>,
    request_count: UsageEvidenceResponse,
    image_input_count: Option<UsageEvidenceResponse>,
    image_output_count: Option<UsageEvidenceResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageDetailsResponse {
    reasoning_output_tokens: Option<UsageEvidenceResponse>,
    image_input_tokens: Option<UsageEvidenceResponse>,
    image_output_tokens: Option<UsageEvidenceResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageDerivedResponse {
    total_input_tokens: Option<i64>,
    total_tokens: Option<i64>,
    known_token_lower_bound: i64,
    token_usage_gap: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct UsageFactResponse {
    schema_version: u16,
    billability: UsageBillability,
    completeness: UsageCompleteness,
    finality: UsageFinality,
    meters: UsageMetersResponse,
    details: UsageDetailsResponse,
    derived: UsageDerivedResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordDetailView {
    identity: RequestRecordIdentityResponse,
    request: RequestRecordRequestResponse,
    requested_model: RequestedModelIdentity,
    logical_model: Option<LogicalModelSnapshotResponse>,
    target: Option<TargetSnapshotResponse>,
    upstream: Option<RequestRecordUpstreamResponse>,
    outcome: RequestRecordOutcomeResponse,
    timing: RequestRecordTimingResponse,
    usage_fact: Option<UsageFactResponse>,
}

fn usage_evidence_response(value: UsageValue) -> Option<UsageEvidenceResponse> {
    match value {
        UsageValue::NotApplicable => None,
        UsageValue::Unavailable => Some(UsageEvidenceResponse {
            quantity: None,
            source: UsageEvidenceSource::Unavailable,
        }),
        UsageValue::Known { quantity, source } => Some(UsageEvidenceResponse {
            quantity: Some(quantity.get()),
            source,
        }),
    }
}

fn usage_fact_response(fact: &UsageFact) -> Result<UsageFactResponse, RequestRecordReadError> {
    let derived = fact.derived_totals().map_err(|error| {
        RequestRecordReadError::InvalidPersistedData(Some(format!(
            "persisted UsageFact derived totals are invalid: {error}"
        )))
    })?;
    let request_count = usage_evidence_response(fact.meters().get(UsageMeter::RequestCount))
        .ok_or_else(|| {
            RequestRecordReadError::InvalidPersistedData(Some(
                "persisted UsageFact request.count is not applicable".to_string(),
            ))
        })?;
    Ok(UsageFactResponse {
        schema_version: fact.schema_version(),
        billability: fact.billability(),
        completeness: fact.completeness(),
        finality: fact.finality(),
        meters: UsageMetersResponse {
            token_uncached_input: usage_evidence_response(
                fact.meters().get(UsageMeter::TokenUncachedInput),
            ),
            token_cache_write: usage_evidence_response(
                fact.meters().get(UsageMeter::TokenCacheWrite),
            ),
            token_cache_read: usage_evidence_response(
                fact.meters().get(UsageMeter::TokenCacheRead),
            ),
            token_output: usage_evidence_response(fact.meters().get(UsageMeter::TokenOutput)),
            request_count,
            image_input_count: usage_evidence_response(
                fact.meters().get(UsageMeter::ImageInputCount),
            ),
            image_output_count: usage_evidence_response(
                fact.meters().get(UsageMeter::ImageOutputCount),
            ),
        },
        details: UsageDetailsResponse {
            reasoning_output_tokens: usage_evidence_response(
                fact.details().get(UsageDetail::ReasoningOutputTokens),
            ),
            image_input_tokens: usage_evidence_response(
                fact.details().get(UsageDetail::ImageInputTokens),
            ),
            image_output_tokens: usage_evidence_response(
                fact.details().get(UsageDetail::ImageOutputTokens),
            ),
        },
        derived: UsageDerivedResponse {
            total_input_tokens: derived.total_input_tokens,
            total_tokens: derived.total_tokens,
            known_token_lower_bound: derived.known_token_lower_bound,
            token_usage_gap: derived.token_usage_gap,
        },
    })
}

fn list_usage_response(
    usage_fact: Option<&UsageFact>,
) -> Result<RequestRecordListUsageResponse, RequestRecordReadError> {
    let Some(fact) = usage_fact else {
        return Ok(RequestRecordListUsageResponse {
            fact_present: false,
            billability: None,
            completeness: None,
            finality: None,
            observed_total_tokens: None,
            known_token_lower_bound: None,
            token_usage_gap: false,
        });
    };
    let derived = fact.derived_totals().map_err(|error| {
        RequestRecordReadError::InvalidPersistedData(Some(format!(
            "persisted UsageFact list summary is invalid: {error}"
        )))
    })?;
    Ok(RequestRecordListUsageResponse {
        fact_present: true,
        billability: Some(fact.billability()),
        completeness: Some(fact.completeness()),
        finality: Some(fact.finality()),
        observed_total_tokens: derived.total_tokens,
        known_token_lower_bound: Some(derived.known_token_lower_bound),
        token_usage_gap: derived.token_usage_gap,
    })
}

impl TryFrom<(RequestRecordListRow, Option<UsageFact>, bool)> for RequestRecordListItemResponse {
    type Error = RequestRecordReadError;

    fn try_from(
        (row, usage_fact, logical_model_exists): (RequestRecordListRow, Option<UsageFact>, bool),
    ) -> Result<Self, Self::Error> {
        let requested_model = RequestedModelIdentity::from_persisted(
            row.requested_model_name,
            row.base_requested_model_name,
            row.resolved_patch_suffix,
        );
        let logical_model = logical_model_response(
            row.logical_model_id,
            row.logical_model_name_snapshot,
            row.logical_model_revision,
            logical_model_exists,
        )?;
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
            },
            requested_model,
            logical_model,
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
                actual_response_mode: row.actual_response_mode,
                downstream_http_status: row.downstream_http_status,
            },
            timing: RequestRecordListTimingResponse {
                received_at: row.received_at,
                completed_at: row.completed_at,
                total_duration_ms: row.total_duration_ms,
            },
            usage: list_usage_response(usage_fact.as_ref())?,
        })
    }
}

impl TryFrom<(RequestRecordRow, Option<UsageFact>, bool)> for RequestRecordDetailView {
    type Error = RequestRecordReadError;

    fn try_from(
        (row, usage_fact, logical_model_exists): (RequestRecordRow, Option<UsageFact>, bool),
    ) -> Result<Self, Self::Error> {
        let requested_model = RequestedModelIdentity::from_persisted(
            row.requested_model_name,
            row.base_requested_model_name,
            row.resolved_patch_suffix,
        );
        let logical_model = logical_model_response(
            row.logical_model_id,
            row.logical_model_name_snapshot,
            row.logical_model_revision,
            logical_model_exists,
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
            },
            requested_model,
            logical_model,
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
                actual_response_mode: row.actual_response_mode,
                downstream_http_status: row.downstream_http_status,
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
            usage_fact: usage_fact.as_ref().map(usage_fact_response).transpose()?,
        })
    }
}

fn logical_model_response(
    id: Option<i64>,
    name_snapshot: Option<String>,
    revision: Option<i64>,
    exists: bool,
) -> Result<Option<LogicalModelSnapshotResponse>, RequestRecordReadError> {
    match (id, name_snapshot, revision) {
        (None, None, None) => Ok(None),
        (Some(id), Some(name_snapshot), Some(revision)) => {
            let snapshot =
                LogicalModelSnapshot::try_new(id, name_snapshot, revision).map_err(|error| {
                    RequestRecordReadError::InvalidPersistedData(Some(format!(
                        "persisted logical model snapshot is invalid: {error}"
                    )))
                })?;
            Ok(Some(LogicalModelSnapshotResponse {
                id: snapshot.id,
                name_snapshot: snapshot.name,
                revision: snapshot.revision,
                exists,
            }))
        }
        _ => Err(inconsistent_record("logical model snapshot")),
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
) -> Result<Option<TargetSnapshotResponse>, RequestRecordReadError> {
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
) -> Result<Option<R>, RequestRecordReadError>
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
) -> Result<Option<UrlMetadataResponse>, RequestRecordReadError> {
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

fn optional_error(
    code: Option<String>,
    http_status: Option<i32>,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<i64>,
    summary: Option<String>,
    summary_truncated: Option<bool>,
    summary_original_bytes: Option<i64>,
) -> Result<Option<RequestRecordErrorFields>, RequestRecordReadError> {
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

fn inconsistent_record(group: &'static str) -> RequestRecordReadError {
    RequestRecordReadError::InvalidPersistedData(Some(format!(
        "RequestRecord contains an incomplete {group}"
    )))
}
