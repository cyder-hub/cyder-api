use serde::Serialize;

use {
    cyder_database::cost_fact::RequestCostSummary,
    cyder_database::request_record::{
        RequestApiKeyHistory, RequestLogicalModelHistory, RequestModelHistory,
        RequestProviderCredentialHistory, RequestProviderHistory, RequestRecordListRow,
        RequestRecordRow, RequestTargetHistory,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome,
        UpstreamProfileType, UpstreamProtocol,
    },
    cyder_domain::logical_model::{
        RequestedModelIdentity, RequestedModelNamespace, RequestedModelVariant,
    },
    cyder_domain::usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
        UsageFinality, UsageMeter, UsageValue,
    },
};

use super::RequestRecordReadError;

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalCredentialResponse {
    id: i64,
    key_prefix: String,
    key_last4: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalApiKeyResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    name: String,
    credential: HistoricalCredentialResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalLogicalModelResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    public_name: String,
    exists: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalProviderResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    provider_key: String,
    name: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalModelResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    public_name: String,
    upstream_model_name: String,
    model_kind: ModelKind,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalSourceSummaryResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    profile_type: UpstreamProfileType,
    upstream_protocol: UpstreamProtocol,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalSourceResponse {
    id: i64,
    version_id: i64,
    version_no: i64,
    profile_type: UpstreamProfileType,
    upstream_protocol: UpstreamProtocol,
    selection_reason: Option<String>,
    provider_credential: Option<HistoricalCredentialResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalTargetSummaryResponse {
    provider: HistoricalProviderResponse,
    model: HistoricalModelResponse,
    source: Option<HistoricalSourceSummaryResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct HistoricalTargetResponse {
    provider: HistoricalProviderResponse,
    model: HistoricalModelResponse,
    source: Option<HistoricalSourceResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestTargetMetadataResponse {
    value: String,
    truncated: bool,
    original_bytes: i64,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListIdentityResponse {
    request_id: String,
    client_request_id: Option<String>,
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
    upstream_outcome: UpstreamOutcome,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListTimingResponse {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
    first_token_after_ms: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListUsageResponse {
    fact_present: bool,
    billability: Option<UsageBillability>,
    completeness: Option<UsageCompleteness>,
    finality: Option<UsageFinality>,
    total_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    observed_total_tokens: Option<i64>,
    known_token_lower_bound: Option<i64>,
    token_usage_gap: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordListCostResponse {
    status: String,
    currency: Option<String>,
    amount_picos: Option<i64>,
    settled: bool,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(super) struct RequestRecordListItemResponse {
    identity: RequestRecordListIdentityResponse,
    api_key: HistoricalApiKeyResponse,
    request: RequestRecordListRequestResponse,
    requested_model: RequestedModelIdentity,
    logical_model: Option<HistoricalLogicalModelResponse>,
    target: Option<HistoricalTargetSummaryResponse>,
    outcome: RequestRecordListOutcomeResponse,
    timing: RequestRecordListTimingResponse,
    usage: RequestRecordListUsageResponse,
    cost: Option<RequestRecordListCostResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordListView {
    pub(super) items: Vec<RequestRecordListItemResponse>,
    pub(super) next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) page: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) page_size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) total: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) snapshot_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordIdentityResponse {
    request_id: String,
    client_request_id: Option<String>,
    client_ip: Option<String>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordRequestResponse {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    method: &'static str,
    route_id: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordUpstreamResponse {
    protocol: Option<UpstreamProtocol>,
    outcome: UpstreamOutcome,
    request_target: Option<RequestTargetMetadataResponse>,
    http_status: Option<i32>,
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
    upstream_request_sent_at: Option<i64>,
    upstream_request_sent_after_ms: Option<i64>,
    upstream_response_headers_after_ms: Option<i64>,
    upstream_first_body_chunk_after_ms: Option<i64>,
    first_response_body_after_ms: Option<i64>,
    first_token_after_ms: Option<i64>,
    max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestRecordEvidenceResponse {
    schema_version: i32,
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
    api_key: HistoricalApiKeyResponse,
    request: RequestRecordRequestResponse,
    requested_model: RequestedModelIdentity,
    logical_model: Option<HistoricalLogicalModelResponse>,
    target: Option<HistoricalTargetResponse>,
    upstream: RequestRecordUpstreamResponse,
    outcome: RequestRecordOutcomeResponse,
    timing: RequestRecordTimingResponse,
    evidence: RequestRecordEvidenceResponse,
    usage_fact: Option<UsageFactResponse>,
}

fn historical_credential(value: RequestProviderCredentialHistory) -> HistoricalCredentialResponse {
    HistoricalCredentialResponse {
        id: value.id,
        key_prefix: value.key_prefix,
        key_last4: value.key_last4,
    }
}

fn historical_api_key(value: RequestApiKeyHistory) -> HistoricalApiKeyResponse {
    HistoricalApiKeyResponse {
        id: value.id,
        version_id: value.version_id,
        version_no: value.version_no,
        name: value.name,
        credential: HistoricalCredentialResponse {
            id: value.credential_id,
            key_prefix: value.key_prefix,
            key_last4: value.key_last4,
        },
    }
}

fn historical_logical_model(value: RequestLogicalModelHistory) -> HistoricalLogicalModelResponse {
    HistoricalLogicalModelResponse {
        id: value.id,
        version_id: value.version_id,
        version_no: value.version_no,
        public_name: value.public_name,
        exists: value.exists,
    }
}

fn historical_provider(value: RequestProviderHistory) -> HistoricalProviderResponse {
    HistoricalProviderResponse {
        id: value.id,
        version_id: value.version_id,
        version_no: value.version_no,
        provider_key: value.provider_key,
        name: value.name,
    }
}

fn historical_model(value: RequestModelHistory) -> HistoricalModelResponse {
    HistoricalModelResponse {
        id: value.id,
        version_id: value.version_id,
        version_no: value.version_no,
        public_name: value.public_name,
        upstream_model_name: value.upstream_model_name,
        model_kind: value.model_kind,
    }
}

fn historical_target_summary(value: RequestTargetHistory) -> HistoricalTargetSummaryResponse {
    HistoricalTargetSummaryResponse {
        provider: historical_provider(value.provider),
        model: historical_model(value.model),
        source: value.source.map(|source| HistoricalSourceSummaryResponse {
            id: source.id,
            version_id: source.version_id,
            version_no: source.version_no,
            profile_type: source.profile_type,
            upstream_protocol: source.upstream_protocol,
        }),
    }
}

fn historical_target(
    value: RequestTargetHistory,
    selection_reason: Option<String>,
) -> HistoricalTargetResponse {
    HistoricalTargetResponse {
        provider: historical_provider(value.provider),
        model: historical_model(value.model),
        source: value.source.map(|source| HistoricalSourceResponse {
            id: source.id,
            version_id: source.version_id,
            version_no: source.version_no,
            profile_type: source.profile_type,
            upstream_protocol: source.upstream_protocol,
            selection_reason,
            provider_credential: source.provider_credential.map(historical_credential),
        }),
    }
}

fn requested_model_identity(
    namespace: &str,
    variant: &str,
    full_name: Option<String>,
    base_name: Option<String>,
    suffix: Option<String>,
) -> Result<RequestedModelIdentity, RequestRecordReadError> {
    let namespace = match namespace {
        "PHYSICAL" => RequestedModelNamespace::Direct,
        "LOGICAL" => RequestedModelNamespace::Logical,
        "UNKNOWN" => RequestedModelNamespace::Unknown,
        _ => return Err(inconsistent_record("requested model namespace")),
    };
    let variant = match variant {
        "BASE" => RequestedModelVariant::Base,
        "SUFFIX" => RequestedModelVariant::Suffix,
        "UNKNOWN" => RequestedModelVariant::Unknown,
        _ => return Err(inconsistent_record("requested model variant")),
    };
    if full_name.is_none() && base_name.is_none() && suffix.is_none() {
        if namespace != RequestedModelNamespace::Direct || variant != RequestedModelVariant::Base {
            return Err(inconsistent_record("requested model identity"));
        }
        return Ok(RequestedModelIdentity {
            namespace: RequestedModelNamespace::Unknown,
            variant: RequestedModelVariant::Unknown,
            full_name,
            base_name,
            suffix,
        });
    }
    if namespace == RequestedModelNamespace::Unknown || variant == RequestedModelVariant::Unknown {
        if namespace != RequestedModelNamespace::Unknown
            || variant != RequestedModelVariant::Unknown
            || full_name.is_some()
            || base_name.is_some()
            || suffix.is_some()
        {
            return Err(inconsistent_record("requested model identity"));
        }
        return Ok(RequestedModelIdentity {
            namespace,
            variant,
            full_name,
            base_name,
            suffix,
        });
    }
    if full_name.as_deref().is_none_or(str::is_empty)
        || variant == RequestedModelVariant::Suffix
            && (base_name.as_deref().is_none_or(str::is_empty)
                || suffix.as_deref().is_none_or(str::is_empty))
        || variant == RequestedModelVariant::Base && suffix.is_some()
    {
        return Err(inconsistent_record("requested model identity"));
    }
    Ok(RequestedModelIdentity {
        namespace,
        variant,
        full_name,
        base_name,
        suffix,
    })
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
        .ok_or_else(|| inconsistent_record("UsageFact request count"))?;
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
            total_input_tokens: None,
            cache_read_input_tokens: None,
            output_tokens: None,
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
        total_input_tokens: derived.total_input_tokens,
        cache_read_input_tokens: fact.meters().get(UsageMeter::TokenCacheRead).quantity(),
        output_tokens: fact.meters().get(UsageMeter::TokenOutput).quantity(),
        observed_total_tokens: derived.total_tokens,
        known_token_lower_bound: Some(derived.known_token_lower_bound),
        token_usage_gap: derived.token_usage_gap,
    })
}

fn list_cost_response(summary: RequestCostSummary) -> RequestRecordListCostResponse {
    let settled = summary.settled_amount_picos.is_some();
    RequestRecordListCostResponse {
        status: summary.settlement_status.unwrap_or(summary.rating_status),
        currency: if settled {
            summary.settlement_currency_code
        } else {
            summary.currency_code
        },
        amount_picos: summary
            .settled_amount_picos
            .or(summary.calculated_amount_picos)
            .or(summary.known_subtotal_amount_picos),
        settled,
    }
}

impl
    TryFrom<(
        RequestRecordListRow,
        Option<UsageFact>,
        Option<RequestCostSummary>,
    )> for RequestRecordListItemResponse
{
    type Error = RequestRecordReadError;

    fn try_from(
        (row, usage_fact, cost_summary): (
            RequestRecordListRow,
            Option<UsageFact>,
            Option<RequestCostSummary>,
        ),
    ) -> Result<Self, Self::Error> {
        let completed_at = row
            .completed_at()
            .ok_or_else(|| inconsistent_record("completion time"))?;
        let requested_model = requested_model_identity(
            &row.requested_model_namespace,
            &row.requested_model_variant,
            row.requested_model_name,
            row.base_requested_model_name,
            row.resolved_patch_suffix,
        )?;
        Ok(Self {
            identity: RequestRecordListIdentityResponse {
                request_id: row.request_id,
                client_request_id: row.client_request_id,
            },
            api_key: historical_api_key(row.api_key),
            request: RequestRecordListRequestResponse {
                operation: row.operation,
                downstream_protocol: row.downstream_protocol,
                stream_mode: row.stream_mode,
            },
            requested_model,
            logical_model: row.logical_model.map(historical_logical_model),
            target: row.target.map(historical_target_summary),
            outcome: RequestRecordListOutcomeResponse {
                status: row.status,
                terminal_stage: row.terminal_stage,
                visibility: row.visibility,
                error_code: row.error_code,
                error_http_status: row.error_http_status,
                upstream_http_status: row.upstream_http_status,
                upstream_outcome: row.upstream_outcome,
                actual_response_mode: row.actual_response_mode,
                downstream_http_status: row.downstream_http_status,
            },
            timing: RequestRecordListTimingResponse {
                received_at: row.received_at,
                completed_at,
                total_duration_ms: row.total_duration_ms,
                first_token_after_ms: row.first_token_after_ms,
            },
            usage: list_usage_response(usage_fact.as_ref())?,
            cost: cost_summary.map(list_cost_response),
        })
    }
}

impl TryFrom<(RequestRecordRow, Option<UsageFact>)> for RequestRecordDetailView {
    type Error = RequestRecordReadError;

    fn try_from(
        (row, usage_fact): (RequestRecordRow, Option<UsageFact>),
    ) -> Result<Self, Self::Error> {
        let completed_at = row
            .completed_at()
            .ok_or_else(|| inconsistent_record("completion time"))?;
        let requested_model = requested_model_identity(
            &row.requested_model_namespace,
            &row.requested_model_variant,
            row.requested_model_name,
            row.base_requested_model_name,
            row.resolved_patch_suffix,
        )?;
        let request_target = match (
            row.upstream_request_target,
            row.upstream_request_target_truncated,
            row.upstream_request_target_original_bytes,
        ) {
            (None, None, None) => None,
            (Some(value), Some(truncated), Some(original_bytes)) => {
                Some(RequestTargetMetadataResponse {
                    value,
                    truncated,
                    original_bytes,
                })
            }
            _ => return Err(inconsistent_record("upstream request-target")),
        };
        match (
            row.error_code.as_ref(),
            row.error_http_status,
            row.error_summary.as_ref(),
            row.error_summary_truncated,
            row.error_summary_original_bytes,
        ) {
            (None, None, None, None, None)
                if row.timeout_phase.is_none() && row.retry_after_seconds.is_none() => {}
            (Some(_), Some(_), Some(_), Some(_), Some(_)) => {}
            _ => return Err(inconsistent_record("error classification")),
        }
        if row
            .target
            .as_ref()
            .and_then(|target| target.source.as_ref())
            .is_some()
            != row.source_selection_reason.is_some()
        {
            return Err(inconsistent_record("Source selection history"));
        }
        let method = if row.operation == RequestOperation::ModelsList {
            "GET"
        } else {
            "POST"
        };
        Ok(Self {
            identity: RequestRecordIdentityResponse {
                request_id: row.request_id,
                client_request_id: row.client_request_id,
                client_ip: row.client_ip,
            },
            api_key: historical_api_key(row.api_key),
            request: RequestRecordRequestResponse {
                operation: row.operation,
                downstream_protocol: row.downstream_protocol,
                stream_mode: row.stream_mode,
                method,
                route_id: row.downstream_route_id,
            },
            requested_model,
            logical_model: row.logical_model.map(historical_logical_model),
            target: row
                .target
                .map(|target| historical_target(target, row.source_selection_reason)),
            upstream: RequestRecordUpstreamResponse {
                protocol: row.upstream_protocol,
                outcome: row.upstream_outcome,
                request_target,
                http_status: row.upstream_http_status,
            },
            outcome: RequestRecordOutcomeResponse {
                status: row.status,
                terminal_stage: row.terminal_stage,
                visibility: row.visibility,
                error_code: row.error_code,
                error_http_status: row.error_http_status,
                timeout_phase: row.timeout_phase,
                retry_after_seconds: row.retry_after_seconds,
                error_summary: row.error_summary,
                error_summary_truncated: row.error_summary_truncated,
                error_summary_original_bytes: row.error_summary_original_bytes,
                actual_response_mode: row.actual_response_mode,
                downstream_http_status: row.downstream_http_status,
            },
            timing: RequestRecordTimingResponse {
                received_at: row.received_at,
                completed_at,
                persisted_at: row.persisted_at,
                total_duration_ms: row.total_duration_ms,
                upstream_request_sent_at: row.upstream_request_sent_at,
                upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
                upstream_response_headers_after_ms: row.upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms: row.upstream_first_body_chunk_after_ms,
                first_response_body_after_ms: row.first_response_body_after_ms,
                first_token_after_ms: row.first_token_after_ms,
                max_upstream_response_idle_ms: row.max_upstream_response_idle_ms,
            },
            evidence: RequestRecordEvidenceResponse {
                schema_version: row.evidence_schema_version,
            },
            usage_fact: usage_fact.as_ref().map(usage_fact_response).transpose()?,
        })
    }
}

fn inconsistent_record(group: &'static str) -> RequestRecordReadError {
    RequestRecordReadError::InvalidPersistedData(Some(format!(
        "RequestRecord contains invalid {group}"
    )))
}
