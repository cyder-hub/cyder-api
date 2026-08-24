use axum::{
    Json,
    body::Body,
    extract::{Path, Query, RawQuery, State, rejection::JsonRejection},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{
            ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_LENGTH,
            CONTENT_TYPE, RANGE,
        },
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

use crate::{
    database::{
        request_artifact::PersistedRequestArtifactV4,
        request_diagnostic::{
            ReconstructedRequestDiagnosticEvent, RequestDiagnosticRecordContext,
            RequestDiagnosticTimeline,
        },
        request_record::{
            RequestRecordListFilters, RequestRecordListQuery, RequestRecordListRow,
            RequestRecordRepository, RequestRecordRow,
        },
    },
    schema::enum_def::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode,
        RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::{
        admin::cost_fact::{CostFactAdminError, CostFactHistory, RerateCostFactResult},
        app_state::{AppState, StateRouter},
        artifact::{
            ARTIFACT_SCHEMA_VERSION_V4, ArtifactBodyRepresentationV1, ArtifactCaptureOutcomeV4,
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
            ArtifactKindV4, ArtifactObjectStateV4, ArtifactPartialReasonV4, ArtifactReadEncoding,
            ArtifactReadOpenError, ArtifactReadStreamError, ArtifactStorageBackendV4,
            ArtifactStorageFormatV1,
        },
        request_evidence::{
            DiagnosticDetailV3, DiagnosticEventKindV3, DiagnosticScopeV3,
            EVIDENCE_ENVELOPE_SCHEMA_VERSION_V10, EvidenceGapReason, MAX_DIAGNOSTIC_EVENTS_V3,
            RequestRecordId, TransformSegmentV3,
        },
        transform::protocols_share_wire_format,
    },
    usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
        UsageFinality, UsageMeter, UsageValue,
    },
    utils::HttpResult,
};

use super::error::BaseError;

#[derive(Debug)]
struct CostFactHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl CostFactHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1514,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: 1515,
            message: message.into(),
        }
    }

    fn unavailable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: 1516,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "CostFact operation failed".to_string(),
        }
    }
}

impl From<CostFactAdminError> for CostFactHttpError {
    fn from(error: CostFactAdminError) -> Self {
        use crate::database::cost_fact::CostFactRepositoryError;

        match error {
            CostFactAdminError::InvalidReason => Self::validation(error.to_string()),
            CostFactAdminError::RequestNotFound { .. } => Self::not_found(error.to_string()),
            CostFactAdminError::InitialCostFactMissing
            | CostFactAdminError::UsageFactMissing
            | CostFactAdminError::InitialContextMissing
            | CostFactAdminError::ModelUnavailable
            | CostFactAdminError::TargetMismatch => Self::unavailable(error.to_string()),
            CostFactAdminError::CostFactRepository(
                CostFactRepositoryError::RequestRecordNotFound(_),
            ) => Self::not_found("RequestRecord was not found"),
            CostFactAdminError::CostFactRepository(CostFactRepositoryError::InitialMissing(_)) => {
                Self::unavailable("RequestRecord has no R7.4 initial CostFact")
            }
            CostFactAdminError::ContextResolutionFailed
            | CostFactAdminError::CostFactRepository(_)
            | CostFactAdminError::ReportedRepository(_)
            | CostFactAdminError::Rating(_)
            | CostFactAdminError::Store(_)
            | CostFactAdminError::Database => Self::internal(),
        }
    }
}

impl IntoResponse for CostFactHttpError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({
                "code": self.code,
                "msg": self.message,
            })),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RerateCostFactRequest {
    reason: String,
}

pub(crate) const DIAGNOSTICS_API_SCHEMA_VERSION_V3: u16 = 3;

const X_CONTENT_TYPE_OPTIONS: &str = "x-content-type-options";
#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestArtifactMetadataResponse {
    artifact_kind: ArtifactKindV4,
    capture_outcome: ArtifactCaptureOutcomeV4,
    partial_reason: Option<ArtifactPartialReasonV4>,
    failure_code: Option<ArtifactFailureCodeV4>,
    body_representation: ArtifactBodyRepresentationV1,
    storage_format: Option<ArtifactStorageFormatV1>,
    content_type: ArtifactContentTypeV4,
    content_encoding: ArtifactContentEncodingV4,
    original_size_bytes: Option<i64>,
    stored_size_bytes: Option<i64>,
    content_sha256: Option<String>,
    object_sha256: Option<String>,
    storage_backend: Option<ArtifactStorageBackendV4>,
    object_state: ArtifactObjectStateV4,
    captured_at: i64,
    object_state_updated_at: i64,
    last_verified_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestArtifactListResponse {
    artifact_schema_version: u32,
    request_id: String,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<i32>,
    artifacts: Vec<RequestArtifactMetadataResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestArtifactRuntimeResponse {
    artifact_schema_version: u32,
    backend: ArtifactStorageBackendV4,
    lifecycle: &'static str,
    accepting: bool,
    backend_errors_by_class: BTreeMap<&'static str, u64>,
    last_backend_error_class: Option<&'static str>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestEvidenceRuntimeResponse {
    evidence_schema_version: u32,
    lifecycle: &'static str,
    accepting: bool,
    degraded: bool,
    queue_capacity: usize,
    queue_depth: usize,
    queue_high_water: usize,
    max_buffered_bytes: usize,
    buffered_bytes: usize,
    buffered_bytes_high_water: usize,
    admission_waiters: usize,
    admission_waiters_high_water: usize,
    in_flight: usize,
    in_flight_high_water: usize,
    enqueued: u64,
    inserted: u64,
    already_persisted: u64,
    conflicts: u64,
    retry_attempts: u64,
    retry_exhausted: u64,
    permanent_failures: u64,
    gap_total: u64,
    gaps_by_reason: BTreeMap<&'static str, u64>,
    notification_pending: usize,
    notification_completed: u64,
    notification_deferred: u64,
    notification_failed: u64,
    finalizations_active: usize,
    finalizations_high_water: usize,
    worker_panics: u64,
    last_success_at: Option<i64>,
    last_error_at: Option<i64>,
    last_recovery_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestArtifactApiError {
    InvalidRequest,
    InvalidKind,
    RecordNotFound,
    StageNotFormed,
    CaptureFailed,
    Missing,
    Corrupt,
    EncodingNotAcceptable,
    RangeNotSupported,
    StorageUnavailable,
    EvidenceInconsistent,
}

impl RequestArtifactApiError {
    const fn contract(self) -> (StatusCode, u16, &'static str) {
        match self {
            Self::InvalidRequest => (StatusCode::BAD_REQUEST, 1001, "request params invalid"),
            Self::InvalidKind => (StatusCode::BAD_REQUEST, 1301, "artifact kind is invalid"),
            Self::RecordNotFound => (StatusCode::NOT_FOUND, 1302, "request record was not found"),
            Self::StageNotFormed => (
                StatusCode::NOT_FOUND,
                1303,
                "request artifact stage was not formed",
            ),
            Self::CaptureFailed => (
                StatusCode::CONFLICT,
                1304,
                "request artifact capture failed",
            ),
            Self::Missing => (
                StatusCode::CONFLICT,
                1305,
                "request artifact object is missing",
            ),
            Self::Corrupt => (
                StatusCode::CONFLICT,
                1306,
                "request artifact object is corrupt",
            ),
            Self::EncodingNotAcceptable => (
                StatusCode::NOT_ACCEPTABLE,
                1307,
                "no acceptable request artifact content encoding is available",
            ),
            Self::RangeNotSupported => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                1308,
                "request artifact range requests are not supported",
            ),
            Self::StorageUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1309,
                "request artifact storage is unavailable",
            ),
            Self::EvidenceInconsistent => (
                StatusCode::SERVICE_UNAVAILABLE,
                1311,
                "request artifact evidence is inconsistent",
            ),
        }
    }
}

impl From<ArtifactReadOpenError> for RequestArtifactApiError {
    fn from(error: ArtifactReadOpenError) -> Self {
        match error {
            ArtifactReadOpenError::RecordNotFound => Self::RecordNotFound,
            ArtifactReadOpenError::StageNotFormed { .. } => Self::StageNotFormed,
            ArtifactReadOpenError::CaptureFailed(_) => Self::CaptureFailed,
            ArtifactReadOpenError::Missing => Self::Missing,
            ArtifactReadOpenError::Corrupt => Self::Corrupt,
            ArtifactReadOpenError::StorageUnavailable => Self::StorageUnavailable,
        }
    }
}

impl IntoResponse for RequestArtifactApiError {
    fn into_response(self) -> Response {
        let (status, code, msg) = self.contract();
        let mut response = (
            status,
            Json(serde_json::json!({ "code": code, "msg": msg })),
        )
            .into_response();
        apply_artifact_common_headers(response.headers_mut());
        response
    }
}

impl From<PersistedRequestArtifactV4> for RequestArtifactMetadataResponse {
    fn from(artifact: PersistedRequestArtifactV4) -> Self {
        let manifest = artifact.initial_manifest;
        Self {
            artifact_kind: manifest.artifact_kind(),
            capture_outcome: manifest.capture_outcome(),
            partial_reason: manifest.partial_reason(),
            failure_code: manifest.failure_code(),
            body_representation: manifest.body_representation(),
            storage_format: manifest.storage_format(),
            content_type: manifest.content_type(),
            content_encoding: manifest.content_encoding(),
            original_size_bytes: manifest.original_size_bytes(),
            stored_size_bytes: manifest.stored_size_bytes(),
            content_sha256: manifest.content_sha256().map(str::to_string),
            object_sha256: manifest.object_sha256().map(str::to_string),
            storage_backend: manifest.storage_backend(),
            object_state: artifact.object_state,
            captured_at: manifest.captured_at(),
            object_state_updated_at: artifact.object_state_updated_at,
            last_verified_at: artifact.last_verified_at,
        }
    }
}

fn apply_artifact_common_headers(headers: &mut HeaderMap) {
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
}

fn parse_artifact_kind(value: &str) -> Result<ArtifactKindV4, RequestArtifactApiError> {
    match value {
        "downstream-request" => Ok(ArtifactKindV4::DownstreamRequest),
        "upstream-request" => Ok(ArtifactKindV4::UpstreamRequest),
        "upstream-response" => Ok(ArtifactKindV4::UpstreamResponse),
        "downstream-response" => Ok(ArtifactKindV4::DownstreamResponse),
        _ => Err(RequestArtifactApiError::InvalidKind),
    }
}

fn map_artifact_read_open_error(
    error: ArtifactReadOpenError,
    request_id: &RequestRecordId,
    artifact_kind: ArtifactKindV4,
) -> RequestArtifactApiError {
    let ArtifactReadOpenError::StageNotFormed {
        operation,
        actual_response_mode,
        downstream_http_status: _,
    } = error
    else {
        return error.into();
    };
    if artifact_kind.is_response() && actual_response_mode == ActualResponseMode::Streaming {
        return RequestArtifactApiError::EvidenceInconsistent;
    }
    if artifact_kind == ArtifactKindV4::DownstreamResponse
        && actual_response_mode == ActualResponseMode::NonStreaming
        && operation != RequestOperation::ModelsList
    {
        crate::warn_event!(
            "artifact.evidence_inconsistent",
            request_id = request_id.as_str(),
            artifact_kind = artifact_kind.as_str(),
            actual_response_mode = actual_response_mode.as_str(),
        );
        return RequestArtifactApiError::EvidenceInconsistent;
    }
    RequestArtifactApiError::StageNotFormed
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct AcceptedArtifactEncodings {
    gzip: Option<u16>,
    wildcard: Option<u16>,
}

impl AcceptedArtifactEncodings {
    fn observe(slot: &mut Option<u16>, quality: u16) {
        *slot = Some(slot.map_or(quality, |current| current.max(quality)));
    }

    fn parse(headers: &HeaderMap) -> Result<Self, RequestArtifactApiError> {
        let mut accepted = Self::default();
        for value in headers.get_all(ACCEPT_ENCODING) {
            let value = value
                .to_str()
                .map_err(|_| RequestArtifactApiError::EncodingNotAcceptable)?;
            for item in value.split(',') {
                let mut parts = item.split(';');
                let coding = parts.next().unwrap_or_default().trim();
                if coding.is_empty() {
                    continue;
                }
                let mut quality = 1_000;
                for parameter in parts {
                    let Some((name, raw_value)) = parameter.trim().split_once('=') else {
                        continue;
                    };
                    if name.trim().eq_ignore_ascii_case("q") {
                        quality = parse_encoding_quality(raw_value.trim()).unwrap_or(0);
                    }
                }
                if coding.eq_ignore_ascii_case("gzip") {
                    Self::observe(&mut accepted.gzip, quality);
                } else if coding == "*" {
                    Self::observe(&mut accepted.wildcard, quality);
                }
            }
        }
        Ok(accepted)
    }

    fn negotiate(self, header_present: bool) -> Option<ArtifactReadEncoding> {
        if !header_present {
            return Some(ArtifactReadEncoding::Gzip);
        }
        let gzip_accepted = self.gzip.map_or_else(
            || self.wildcard.is_some_and(|quality| quality > 0),
            |quality| quality > 0,
        );
        gzip_accepted.then_some(ArtifactReadEncoding::Gzip)
    }
}

fn parse_encoding_quality(value: &str) -> Option<u16> {
    let quality = value.parse::<f32>().ok()?;
    if !quality.is_finite() || !(0.0..=1.0).contains(&quality) {
        return None;
    }
    Some((quality * 1_000.0).round() as u16)
}

fn negotiate_artifact_encoding(
    headers: &HeaderMap,
) -> Result<ArtifactReadEncoding, RequestArtifactApiError> {
    AcceptedArtifactEncodings::parse(headers)?
        .negotiate(headers.contains_key(ACCEPT_ENCODING))
        .ok_or(RequestArtifactApiError::EncodingNotAcceptable)
}

fn artifact_content_type(
    content_type: ArtifactContentTypeV4,
    source_encoding: ArtifactContentEncodingV4,
) -> &'static str {
    if source_encoding != ArtifactContentEncodingV4::Identity {
        return "application/octet-stream";
    }
    match content_type {
        ArtifactContentTypeV4::Json => "application/json",
        ArtifactContentTypeV4::Text => "text/plain",
        ArtifactContentTypeV4::Binary | ArtifactContentTypeV4::Unknown => {
            "application/octet-stream"
        }
    }
}

fn artifact_filename(
    request_id: &RequestRecordId,
    artifact_kind: ArtifactKindV4,
    content_type: ArtifactContentTypeV4,
    source_encoding: ArtifactContentEncodingV4,
) -> String {
    let extension = if source_encoding != ArtifactContentEncodingV4::Identity {
        "bin"
    } else {
        match content_type {
            ArtifactContentTypeV4::Json => "json",
            ArtifactContentTypeV4::Text => "txt",
            ArtifactContentTypeV4::Binary | ArtifactContentTypeV4::Unknown => "bin",
        }
    };
    format!(
        "attachment; filename=\"cyder-{}-{}.{}\"",
        request_id.as_str(),
        artifact_kind.file_token(),
        extension
    )
}

fn artifact_stream_body(mut stream: crate::service::artifact::ArtifactReadStream) -> Body {
    Body::from_stream(async_stream::stream! {
        let mut terminal_error = None;
        while let Some(chunk) = stream.next_chunk().await {
            match chunk {
                Ok(chunk) => yield Ok::<_, std::io::Error>(chunk),
                Err(error) => {
                    terminal_error = Some(error);
                    break;
                }
            }
        }
        stream.wait_finished().await;
        if let Some(error) = terminal_error {
            let message = match error {
                ArtifactReadStreamError::Corrupt => "request artifact integrity verification failed",
                ArtifactReadStreamError::StorageUnavailable => "request artifact storage read failed",
            };
            yield Err(std::io::Error::other(message));
        }
    })
}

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
    known_token_lower_bound_min: Option<i64>,
    known_token_lower_bound_max: Option<i64>,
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
                known_token_lower_bound_min: value.known_token_lower_bound_min,
                known_token_lower_bound_max: value.known_token_lower_bound_max,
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
struct RequestRecordListItemResponse {
    identity: RequestRecordListIdentityResponse,
    request: RequestRecordListRequestResponse,
    target: Option<TargetSnapshotSummaryResponse>,
    outcome: RequestRecordListOutcomeResponse,
    timing: RequestRecordListTimingResponse,
    usage: RequestRecordListUsageResponse,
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
struct RequestRecordDetailResponse {
    identity: RequestRecordIdentityResponse,
    request: RequestRecordRequestResponse,
    target: Option<TargetSnapshotResponse>,
    upstream: Option<RequestRecordUpstreamResponse>,
    outcome: RequestRecordOutcomeResponse,
    timing: RequestRecordTimingResponse,
    usage_fact: Option<UsageFactResponse>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestDiagnosticTimelineResponse {
    diagnostics_schema_version: u16,
    request_id: String,
    event_count: u16,
    has_truncation: bool,
    transform_context: TransformContextResponse,
    events: Vec<RequestDiagnosticEventResponse>,
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum TransformSegmentStatusResponse {
    NotReached,
    NotRequired,
    Observed,
    EvidenceIncomplete,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestTransformSegmentContextResponse {
    segment: TransformSegmentV3,
    status: TransformSegmentStatusResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ResponseTransformSegmentContextResponse {
    segment: Option<TransformSegmentV3>,
    status: TransformSegmentStatusResponse,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct TransformContextResponse {
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: Option<UpstreamProtocol>,
    request_segment: RequestTransformSegmentContextResponse,
    response_segment: ResponseTransformSegmentContextResponse,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TransformSegmentEvidence {
    has_event: bool,
    has_issue: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TransformEventPresence {
    request: TransformSegmentEvidence,
    non_stream_response: TransformSegmentEvidence,
    stream_response: TransformSegmentEvidence,
}

impl TransformEventPresence {
    fn try_from_events(events: &[ReconstructedRequestDiagnosticEvent]) -> Result<Self, BaseError> {
        let mut presence = Self::default();
        let mut request_has_summary = false;
        let mut non_stream_has_summary = false;
        let mut stream_has_summary = false;
        for event in events {
            let (segment, is_summary, is_issue) = match &event.detail {
                DiagnosticDetailV3::TransformSegmentSummarized(detail) => {
                    (detail.segment, true, false)
                }
                DiagnosticDetailV3::TransformIssueGrouped(detail) => (detail.segment, false, true),
                _ => continue,
            };
            let (evidence, has_summary) = match segment {
                TransformSegmentV3::Request => (&mut presence.request, &mut request_has_summary),
                TransformSegmentV3::NonStreamResponse => (
                    &mut presence.non_stream_response,
                    &mut non_stream_has_summary,
                ),
                TransformSegmentV3::StreamResponse => {
                    (&mut presence.stream_response, &mut stream_has_summary)
                }
            };
            evidence.has_event = true;
            evidence.has_issue |= is_issue;
            *has_summary |= is_summary;
        }
        if (presence.request.has_issue && !request_has_summary)
            || (presence.non_stream_response.has_issue && !non_stream_has_summary)
            || (presence.stream_response.has_issue && !stream_has_summary)
        {
            return Err(inconsistent_diagnostics());
        }
        Ok(presence)
    }
}

impl TransformContextResponse {
    fn try_new(
        record: &RequestDiagnosticRecordContext,
        events: &[ReconstructedRequestDiagnosticEvent],
    ) -> Result<Self, BaseError> {
        let presence = TransformEventPresence::try_from_events(events)?;
        let request_status = request_transform_status(record, presence.request);
        let response_segment = response_transform_context(record, presence)?;
        Ok(Self {
            downstream_protocol: record.downstream_protocol,
            upstream_protocol: record.upstream_protocol,
            request_segment: RequestTransformSegmentContextResponse {
                segment: TransformSegmentV3::Request,
                status: request_status,
            },
            response_segment,
        })
    }
}

fn response_transform_context(
    record: &RequestDiagnosticRecordContext,
    presence: TransformEventPresence,
) -> Result<ResponseTransformSegmentContextResponse, BaseError> {
    let (segment, evidence) = match record.actual_response_mode {
        ActualResponseMode::NonStreaming => {
            if presence.stream_response.has_event {
                return Err(inconsistent_diagnostics());
            }
            (
                Some(TransformSegmentV3::NonStreamResponse),
                presence.non_stream_response,
            )
        }
        ActualResponseMode::Streaming => {
            if presence.non_stream_response.has_event {
                return Err(inconsistent_diagnostics());
            }
            (
                Some(TransformSegmentV3::StreamResponse),
                presence.stream_response,
            )
        }
        ActualResponseMode::NotFormed => match (
            presence.non_stream_response.has_event,
            presence.stream_response.has_event,
        ) {
            (false, false) => {
                return Ok(ResponseTransformSegmentContextResponse {
                    segment: None,
                    status: TransformSegmentStatusResponse::NotReached,
                });
            }
            (true, false) => (
                Some(TransformSegmentV3::NonStreamResponse),
                presence.non_stream_response,
            ),
            (false, true) => (
                Some(TransformSegmentV3::StreamResponse),
                presence.stream_response,
            ),
            (true, true) => return Err(inconsistent_diagnostics()),
        },
    };
    Ok(ResponseTransformSegmentContextResponse {
        segment,
        status: response_transform_status(record, evidence),
    })
}

fn request_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    let request_transform_terminal =
        record.terminal_stage == ExecutionStage::Transform && record.upstream_http_status.is_none();
    if request_transform_terminal && !evidence.has_issue {
        return TransformSegmentStatusResponse::EvidenceIncomplete;
    }
    if evidence.has_event {
        return TransformSegmentStatusResponse::Observed;
    }
    let request_not_reached = record.upstream_protocol.is_none()
        || matches!(
            record.terminal_stage,
            ExecutionStage::Receive
                | ExecutionStage::Authentication
                | ExecutionStage::Parse
                | ExecutionStage::Capability
        );
    if request_not_reached {
        return TransformSegmentStatusResponse::NotReached;
    }
    if record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    }) {
        TransformSegmentStatusResponse::NotRequired
    } else {
        TransformSegmentStatusResponse::EvidenceIncomplete
    }
}

fn response_transform_status(
    record: &RequestDiagnosticRecordContext,
    evidence: TransformSegmentEvidence,
) -> TransformSegmentStatusResponse {
    let response_transform_terminal = record.terminal_stage == ExecutionStage::Transform
        && record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    if response_transform_terminal && !evidence.has_issue {
        return TransformSegmentStatusResponse::EvidenceIncomplete;
    }
    if evidence.has_event {
        return TransformSegmentStatusResponse::Observed;
    }
    let response_not_reached = record.terminal_stage == ExecutionStage::Connect
        || !record
            .upstream_http_status
            .is_some_and(|status| (200..300).contains(&status));
    if response_not_reached {
        return TransformSegmentStatusResponse::NotReached;
    }
    if record.upstream_protocol.is_some_and(|upstream_protocol| {
        protocols_share_wire_format(record.downstream_protocol, upstream_protocol)
    }) {
        TransformSegmentStatusResponse::NotRequired
    } else {
        TransformSegmentStatusResponse::EvidenceIncomplete
    }
}

fn inconsistent_diagnostics() -> BaseError {
    BaseError::InternalServerError(Some("Request diagnostics are inconsistent".to_string()))
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestDiagnosticEventResponse {
    sequence: u16,
    scope: DiagnosticScopeV3,
    stage: ExecutionStage,
    kind: DiagnosticEventKindV3,
    event_schema_version: u16,
    occurred_after_ms: i64,
    summary: String,
    summary_truncated: bool,
    summary_original_bytes: u64,
    detail: RequestDiagnosticDetailResponse,
}

#[derive(Debug, PartialEq, Eq)]
struct RequestDiagnosticDetailResponse(DiagnosticDetailV3);

#[derive(Serialize)]
struct EmptyDiagnosticDetailResponse {}

#[derive(Serialize)]
struct UsageObservationDegradedDetailResponse {
    reason: crate::usage::UsageIssueReason,
    affected_fields: Vec<&'static str>,
}

#[derive(Serialize)]
struct PatchEvaluatedDetailResponse<'a> {
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<&'a str>,
    suffix_truncated: Option<bool>,
    suffix_original_bytes: Option<usize>,
    executable: bool,
    relevant_layer_count: u32,
    applied_count: u32,
    overridden_count: u32,
    conflict_count: u32,
    failure: Option<crate::service::request_evidence::PatchEvaluationFailureKindV1>,
}

#[derive(Serialize)]
struct PatchRuleAppliedDetailResponse<'a> {
    variant_id: i64,
    rule_id: i64,
    origin: crate::service::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: crate::schema::enum_def::RequestPatchOperation,
    application_order: u32,
}

#[derive(Serialize)]
struct PatchRuleOverriddenDetailResponse<'a> {
    variant_id: i64,
    rule_id: i64,
    origin: crate::service::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    target: &'a str,
    target_truncated: bool,
    target_original_bytes: usize,
    action: crate::schema::enum_def::RequestPatchOperation,
    effective_rule_id: i64,
}

#[derive(Serialize)]
struct PatchConflictDetailResponse<'a> {
    lower_variant_id: i64,
    lower_rule_id: i64,
    lower_origin: crate::service::request_evidence::PatchVariantOriginV1,
    higher_variant_id: i64,
    higher_rule_id: i64,
    higher_origin: crate::service::request_evidence::PatchVariantOriginV1,
    placement: crate::schema::enum_def::RequestPatchPlacement,
    lower_target: &'a str,
    lower_target_truncated: bool,
    lower_target_original_bytes: usize,
    higher_target: &'a str,
    higher_target_truncated: bool,
    higher_target_original_bytes: usize,
    target_relation: crate::service::request_evidence::PatchTargetRelationV1,
}

impl Serialize for RequestDiagnosticDetailResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match &self.0 {
            DiagnosticDetailV3::SourceSelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::SourceSelectionFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::AclAllowed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::AclDenied(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::GovernanceAdmitted => {
                EmptyDiagnosticDetailResponse {}.serialize(serializer)
            }
            DiagnosticDetailV3::GovernanceRejected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::GovernanceFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::ProviderKeySelected(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::ProviderKeySelectionFailed(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::PatchEvaluated(detail) => PatchEvaluatedDetailResponse {
                source_id: detail.source_id,
                model_id: detail.model_id,
                suffix: detail.suffix.as_ref().map(|suffix| suffix.value()),
                suffix_truncated: detail.suffix.as_ref().map(|suffix| suffix.truncated()),
                suffix_original_bytes: detail.suffix.as_ref().map(|suffix| suffix.original_bytes()),
                executable: detail.executable,
                relevant_layer_count: detail.relevant_layer_count,
                applied_count: detail.applied_count,
                overridden_count: detail.overridden_count,
                conflict_count: detail.conflict_count,
                failure: detail.failure,
            }
            .serialize(serializer),
            DiagnosticDetailV3::PatchLayer(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::PatchRuleApplied(detail) => PatchRuleAppliedDetailResponse {
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                application_order: detail.application_order,
            }
            .serialize(serializer),
            DiagnosticDetailV3::PatchRuleOverridden(detail) => PatchRuleOverriddenDetailResponse {
                variant_id: detail.variant_id,
                rule_id: detail.rule_id,
                origin: detail.origin,
                placement: detail.placement,
                target: detail.target.value(),
                target_truncated: detail.target.truncated(),
                target_original_bytes: detail.target.original_bytes(),
                action: detail.action,
                effective_rule_id: detail.effective_rule_id,
            }
            .serialize(serializer),
            DiagnosticDetailV3::PatchConflict(detail) => PatchConflictDetailResponse {
                lower_variant_id: detail.lower_variant_id,
                lower_rule_id: detail.lower_rule_id,
                lower_origin: detail.lower_origin,
                higher_variant_id: detail.higher_variant_id,
                higher_rule_id: detail.higher_rule_id,
                higher_origin: detail.higher_origin,
                placement: detail.placement,
                lower_target: detail.lower_target.value(),
                lower_target_truncated: detail.lower_target.truncated(),
                lower_target_original_bytes: detail.lower_target.original_bytes(),
                higher_target: detail.higher_target.value(),
                higher_target_truncated: detail.higher_target.truncated(),
                higher_target_original_bytes: detail.higher_target.original_bytes(),
                target_relation: detail.target_relation,
            }
            .serialize(serializer),
            DiagnosticDetailV3::TransformSegmentSummarized(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::TransformIssueGrouped(detail) => detail.serialize(serializer),
            DiagnosticDetailV3::UsageObservationDegraded(detail) => {
                UsageObservationDegradedDetailResponse {
                    reason: detail.reason,
                    affected_fields: detail
                        .affected_fields
                        .fields()
                        .map(|field| field.as_str())
                        .collect(),
                }
                .serialize(serializer)
            }
            DiagnosticDetailV3::CollectionTruncated(detail) => detail.serialize(serializer),
        }
    }
}

impl TryFrom<RequestDiagnosticTimeline> for RequestDiagnosticTimelineResponse {
    type Error = BaseError;

    fn try_from(timeline: RequestDiagnosticTimeline) -> Result<Self, Self::Error> {
        if timeline.events.len() > MAX_DIAGNOSTIC_EVENTS_V3 {
            return Err(BaseError::InternalServerError(Some(
                "Request diagnostics exceed the public event limit".to_string(),
            )));
        }
        let event_count = u16::try_from(timeline.events.len()).map_err(|_| {
            BaseError::InternalServerError(Some(
                "Request diagnostics exceed the public event limit".to_string(),
            ))
        })?;
        let transform_context =
            TransformContextResponse::try_new(&timeline.record_context, &timeline.events)?;
        Ok(Self {
            diagnostics_schema_version: DIAGNOSTICS_API_SCHEMA_VERSION_V3,
            request_id: timeline.request_id,
            event_count,
            has_truncation: timeline.has_truncation,
            transform_context,
            events: timeline.events.into_iter().map(Into::into).collect(),
        })
    }
}

impl From<ReconstructedRequestDiagnosticEvent> for RequestDiagnosticEventResponse {
    fn from(event: ReconstructedRequestDiagnosticEvent) -> Self {
        let kind = event.detail.kind();
        Self {
            sequence: event.sequence,
            scope: event.scope,
            stage: event.stage,
            kind,
            event_schema_version: event.event_schema_version,
            occurred_after_ms: event.occurred_after_ms,
            summary: event.summary,
            summary_truncated: event.summary_truncated,
            summary_original_bytes: event.summary_original_bytes,
            detail: RequestDiagnosticDetailResponse(event.detail),
        }
    }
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

fn usage_fact_response(fact: &UsageFact) -> Result<UsageFactResponse, BaseError> {
    let derived = fact.derived_totals().map_err(|error| {
        BaseError::InternalServerError(Some(format!(
            "persisted UsageFact derived totals are invalid: {error}"
        )))
    })?;
    let request_count = usage_evidence_response(fact.meters().get(UsageMeter::RequestCount))
        .ok_or_else(|| {
            BaseError::InternalServerError(Some(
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
) -> Result<RequestRecordListUsageResponse, BaseError> {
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
        BaseError::InternalServerError(Some(format!(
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

impl TryFrom<(RequestRecordListRow, Option<UsageFact>)> for RequestRecordListItemResponse {
    type Error = BaseError;

    fn try_from(
        (row, usage_fact): (RequestRecordListRow, Option<UsageFact>),
    ) -> Result<Self, Self::Error> {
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

impl TryFrom<(RequestRecordRow, Option<UsageFact>)> for RequestRecordDetailResponse {
    type Error = BaseError;

    fn try_from(
        (row, usage_fact): (RequestRecordRow, Option<UsageFact>),
    ) -> Result<Self, Self::Error> {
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

fn inconsistent_record(group: &'static str) -> BaseError {
    BaseError::InternalServerError(Some(format!(
        "RequestRecord contains an incomplete {group}"
    )))
}

async fn get_request_record_artifacts(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestArtifactListResponse>, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let request_id =
        RequestRecordId::parse(&request_id).map_err(|_| RequestArtifactApiError::InvalidRequest)?;
    let mut context = RequestRecordRepository::get_artifact_record_context(
        &app_state.database,
        request_id.as_str(),
    )
    .await
    .map_err(|error| match error {
        BaseError::NotFound(_) => RequestArtifactApiError::RecordNotFound,
        _ => RequestArtifactApiError::StorageUnavailable,
    })?;
    if context.artifacts.len() > ArtifactKindV4::ALL.len() {
        return Err(RequestArtifactApiError::StorageUnavailable);
    }
    context
        .artifacts
        .sort_by_key(|artifact| artifact.initial_manifest.artifact_kind().canonical_order());
    Ok(HttpResult::new(RequestArtifactListResponse {
        artifact_schema_version: ARTIFACT_SCHEMA_VERSION_V4,
        request_id: request_id.as_str().to_string(),
        actual_response_mode: context.actual_response_mode,
        downstream_http_status: context.downstream_http_status,
        artifacts: context.artifacts.into_iter().map(Into::into).collect(),
    }))
}

async fn get_request_record_artifact_content(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path((request_id, artifact_kind)): Path<(String, String)>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Result<Response, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let request_id =
        RequestRecordId::parse(&request_id).map_err(|_| RequestArtifactApiError::InvalidRequest)?;
    let artifact_kind = parse_artifact_kind(&artifact_kind)?;
    let context = RequestRecordRepository::get_artifact_record_context(
        &app_state.database,
        request_id.as_str(),
    )
    .await
    .map_err(|error| match error {
        BaseError::NotFound(_) => RequestArtifactApiError::RecordNotFound,
        _ => RequestArtifactApiError::StorageUnavailable,
    })?;
    let artifact = context
        .artifacts
        .into_iter()
        .find(|artifact| artifact.initial_manifest.artifact_kind() == artifact_kind)
        .ok_or_else(|| {
            map_artifact_read_open_error(
                ArtifactReadOpenError::StageNotFormed {
                    operation: context.operation,
                    actual_response_mode: context.actual_response_mode,
                    downstream_http_status: context.downstream_http_status,
                },
                &request_id,
                artifact_kind,
            )
        })?;
    if artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed {
        return Err(RequestArtifactApiError::CaptureFailed);
    }
    if headers.contains_key(RANGE) {
        return Err(RequestArtifactApiError::RangeNotSupported);
    }
    let encoding = negotiate_artifact_encoding(&headers)?;
    debug_assert_eq!(encoding, ArtifactReadEncoding::Gzip);
    let stream = app_state
        .artifact_reader
        .open_persisted(request_id.clone(), artifact, encoding)
        .await
        .map_err(|error| map_artifact_read_open_error(error, &request_id, artifact_kind))?;
    let filename = artifact_filename(
        &request_id,
        artifact_kind,
        stream.content_type,
        stream.source_content_encoding,
    );
    let content_type = artifact_content_type(stream.content_type, stream.source_content_encoding);
    let content_length = stream.content_length;
    let response_encoding = stream.encoding;
    let mut response = Response::new(artifact_stream_body(stream));
    *response.status_mut() = StatusCode::OK;
    let response_headers = response.headers_mut();
    apply_artifact_common_headers(response_headers);
    response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response_headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&content_length.to_string())
            .expect("u64 content length must be a valid header value"),
    );
    response_headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&filename)
            .expect("typed request ID and Artifact kind must form a safe ASCII filename"),
    );
    debug_assert_eq!(response_encoding, ArtifactReadEncoding::Gzip);
    response_headers.insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    Ok(response)
}

async fn get_request_artifact_runtime(
    State(app_state): State<std::sync::Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestArtifactRuntimeResponse>, RequestArtifactApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(RequestArtifactApiError::InvalidRequest);
    }
    let snapshot = app_state.artifact_writer.runtime_snapshot();
    Ok(HttpResult::new(RequestArtifactRuntimeResponse {
        artifact_schema_version: ARTIFACT_SCHEMA_VERSION_V4,
        backend: app_state.artifact_writer.storage_backend(),
        lifecycle: snapshot.lifecycle.as_str(),
        accepting: snapshot.accepting,
        backend_errors_by_class: crate::service::artifact::ArtifactRuntimeErrorClass::ALL
            .into_iter()
            .map(|class| {
                (
                    class.as_str(),
                    snapshot
                        .backend_errors_by_class
                        .get(&class)
                        .copied()
                        .unwrap_or(0),
                )
            })
            .collect(),
        last_backend_error_class: snapshot
            .last_backend_error_class
            .map(|class| class.as_str()),
        last_error_at: snapshot.last_error_at,
        last_recovery_at: snapshot.last_recovery_at,
    }))
}

async fn get_request_evidence_runtime(
    State(app_state): State<std::sync::Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestEvidenceRuntimeResponse>, BaseError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(BaseError::ParamInvalid(Some(
            "request evidence runtime does not accept query parameters".to_string(),
        )));
    }
    let snapshot = app_state.evidence_writer.snapshot();
    let degraded = snapshot.gap_total > 0
        || snapshot.retry_exhausted > 0
        || snapshot.permanent_failures > 0
        || snapshot.worker_panics > 0
        || matches!(
            snapshot.lifecycle,
            crate::service::request_evidence::EvidenceWriterLifecycle::Failed
        );
    Ok(HttpResult::new(RequestEvidenceRuntimeResponse {
        evidence_schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V10,
        lifecycle: snapshot.lifecycle.as_str(),
        accepting: snapshot.lifecycle.accepting(),
        degraded,
        queue_capacity: snapshot.queue_capacity,
        queue_depth: snapshot.queue_depth,
        queue_high_water: snapshot.queue_high_water,
        max_buffered_bytes: snapshot.max_buffered_bytes,
        buffered_bytes: snapshot.buffered_bytes,
        buffered_bytes_high_water: snapshot.buffered_bytes_high_water,
        admission_waiters: snapshot.admission_waiters,
        admission_waiters_high_water: snapshot.admission_waiters_high_water,
        in_flight: snapshot.in_flight,
        in_flight_high_water: snapshot.in_flight_high_water,
        enqueued: snapshot.enqueued,
        inserted: snapshot.inserted,
        already_persisted: snapshot.already_persisted,
        conflicts: snapshot.conflicts,
        retry_attempts: snapshot.retry_attempts,
        retry_exhausted: snapshot.retry_exhausted,
        permanent_failures: snapshot.permanent_failures,
        gap_total: snapshot.gap_total,
        gaps_by_reason: EvidenceGapReason::ALL
            .into_iter()
            .map(|reason| {
                (
                    reason.as_str(),
                    snapshot.gaps_by_reason.get(&reason).copied().unwrap_or(0),
                )
            })
            .collect(),
        notification_pending: snapshot.notification_pending,
        notification_completed: snapshot.notification_completed,
        notification_deferred: snapshot.notification_deferred,
        notification_failed: snapshot.notification_failed,
        finalizations_active: snapshot.finalizations_active,
        finalizations_high_water: snapshot.finalizations_high_water,
        worker_panics: snapshot.worker_panics,
        last_success_at: snapshot.last_success_at,
        last_error_at: snapshot.last_error_at,
        last_recovery_at: snapshot.last_recovery_at,
    }))
}

async fn list_request_records(
    State(app_state): State<std::sync::Arc<AppState>>,
    Query(params): Query<RequestRecordQueryParams>,
) -> Result<HttpResult<RequestRecordListResponse>, BaseError> {
    let page = RequestRecordRepository::list(&app_state.database, params.try_into()?).await?;
    let mut usage_facts = page.usage_facts;
    let items = page
        .items
        .into_iter()
        .map(|row| {
            let usage_fact = usage_facts.remove(&row.record_id());
            RequestRecordListItemResponse::try_from((row, usage_fact))
        })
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
    let row = RequestRecordRepository::get_with_usage_fact_by_request_id(
        &app_state.database,
        request_id.as_str(),
    )
    .await?;
    Ok(HttpResult::new(row.try_into()?))
}

async fn get_request_record_cost_facts(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<CostFactHistory>, CostFactHttpError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(CostFactHttpError::validation(
            "cost-facts does not accept query parameters",
        ));
    }
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| CostFactHttpError::validation(error.to_string()))?;
    let history = app_state
        .admin
        .cost_fact
        .history(request_id.as_str())
        .await
        .map_err(CostFactHttpError::from)?;
    Ok(HttpResult::new(history))
}

async fn rerate_request_record_cost_facts(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    payload: Result<Json<RerateCostFactRequest>, JsonRejection>,
) -> Result<HttpResult<RerateCostFactResult>, CostFactHttpError> {
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| CostFactHttpError::validation(error.to_string()))?;
    let Json(request) = payload
        .map_err(|error| CostFactHttpError::validation(format!("invalid JSON body: {error}")))?;
    let result = app_state
        .admin
        .cost_fact
        .rerate(request_id.as_str(), request.reason)
        .await
        .map_err(CostFactHttpError::from)?;
    Ok(HttpResult::new(result))
}

async fn get_request_record_diagnostics(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestDiagnosticTimelineResponse>, BaseError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(BaseError::ParamInvalid(Some(
            "diagnostics does not accept query parameters".to_string(),
        )));
    }
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| BaseError::ParamInvalid(Some(error.to_string())))?;
    let timeline = RequestRecordRepository::get_diagnostics_by_request_id(
        &app_state.database,
        request_id.as_str(),
    )
    .await?;
    Ok(HttpResult::new(timeline.try_into()?))
}

pub fn create_request_record_router() -> StateRouter {
    StateRouter::new()
        .route(
            "/request-evidence/runtime",
            get(get_request_evidence_runtime),
        )
        .route(
            "/request-artifacts/runtime",
            get(get_request_artifact_runtime),
        )
        .route("/request-records", get(list_request_records))
        .route("/request-records/{request_id}", get(get_request_record))
        .route(
            "/request-records/{request_id}/cost-facts",
            get(get_request_record_cost_facts),
        )
        .route(
            "/request-records/{request_id}/cost-facts/rerate",
            post(rerate_request_record_cost_facts),
        )
        .route(
            "/request-records/{request_id}/artifacts",
            get(get_request_record_artifacts),
        )
        .route(
            "/request-records/{request_id}/artifacts/{artifact_kind}/content",
            get(get_request_record_artifact_content),
        )
        .route(
            "/request-records/{request_id}/diagnostics",
            get(get_request_record_diagnostics),
        )
}

#[cfg(test)]
mod tests {
    use std::{fs, io::Read, path::PathBuf, sync::Arc};

    use axum::{
        body::{Body, to_bytes},
        http::{
            HeaderMap, HeaderValue, Method, Request, StatusCode,
            header::{
                self, ACCEPT_ENCODING, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING,
                CONTENT_LENGTH, CONTENT_TYPE,
            },
        },
    };
    use bytes::Bytes;
    use flate2::read::GzDecoder;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::{
        DIAGNOSTICS_API_SCHEMA_VERSION_V3, RequestArtifactApiError,
        RequestDiagnosticDetailResponse, RequestRecordListQuery, RequestRecordQueryParams,
        TransformContextResponse, TransformEventPresence, TransformSegmentEvidence,
        TransformSegmentStatusResponse, create_request_record_router, negotiate_artifact_encoding,
        parse_artifact_kind, request_transform_status, response_transform_context,
        response_transform_status,
    };
    use crate::{
        cost::rating::{
            RatingEngineInput, RatingRequestOutcome, RatingStatus, RatingTrigger, rate_cost_fact,
        },
        database::{
            TestDatabase,
            cost_fact::CostFactRepository,
            request_diagnostic::RequestDiagnosticRecordContext,
            request_record::{
                RequestRecordRepository, models_list_record_fixture, parse_error_record_fixture,
                success_record_fixture,
            },
        },
        schema::enum_def::{
            ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode,
            RequestOperation, RequestRecordStatus, RequestStreamMode, ResponseVisibility,
            UpstreamProtocol,
        },
        service::{
            app_state::{AppState, create_test_app_state},
            artifact::{
                ArtifactCaptureRequestV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
                ArtifactFailureCodeV4, ArtifactInitialManifestV4, ArtifactKindV4,
                ArtifactObjectStateV4, ArtifactPartialReasonV4, ArtifactReadEncoding,
                ArtifactStorageBackendV4, ArtifactStreamCaptureRequestV4,
                ArtifactStreamFinalOutcomeV4, FailedArtifactManifestInputV4,
            },
            request_evidence::{
                DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, DiagnosticCollectorV3, EvidenceEnvelopeV10,
                EvidenceErrorCategory, EvidenceGapReason, MAX_DIAGNOSTIC_EVENTS_V3,
                RequestRecordId, TransformSegmentV3,
            },
        },
        usage::{
            UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter,
            UsageObservation, UsageProducerProfile,
        },
    };

    fn complete_openai_usage_fact() -> UsageFact {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        for (meter, quantity, source) in [
            (
                UsageMeter::TokenUncachedInput,
                7,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::TokenCacheRead,
                3,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::TokenOutput,
                5,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::ImageInputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::ImageOutputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
        ] {
            observation
                .observe_meter(meter, quantity, source)
                .expect("UsageFact meter fixture should be valid");
        }
        observation
            .observe_detail(
                UsageDetail::ReasoningOutputTokens,
                2,
                UsageEvidenceSource::ProviderReported,
            )
            .expect("UsageFact detail fixture should be valid");
        UsageFact::freeze(observation, UsageFinality::Final)
            .expect("UsageFact fixture should freeze")
            .fact
    }

    fn partial_openai_usage_fact() -> UsageFact {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        observation
            .observe_meter(
                UsageMeter::TokenUncachedInput,
                7,
                UsageEvidenceSource::ProviderReported,
            )
            .expect("partial UsageFact meter fixture should be valid");
        UsageFact::freeze(observation, UsageFinality::NonFinal)
            .expect("partial UsageFact fixture should freeze")
            .fact
    }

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

    async fn send_json(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Value,
    ) -> axum::response::Response {
        create_request_record_router()
            .with_state(Arc::clone(app_state))
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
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

    fn decode_gzip(body: &[u8]) -> Vec<u8> {
        let mut decoder = GzDecoder::new(body);
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        decoded
    }

    async fn send_with_headers(
        app_state: &Arc<AppState>,
        uri: &str,
        headers: &[(&str, &str)],
    ) -> axum::response::Response {
        let mut request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        for (name, value) in headers {
            request.headers_mut().insert(
                name.parse::<axum::http::HeaderName>().unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        create_request_record_router()
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .expect("request Artifact router should respond")
    }

    async fn persist_artifact_record(
        app_state: &Arc<AppState>,
        request_id: &str,
        captures: Vec<(
            ArtifactKindV4,
            ArtifactContentTypeV4,
            ArtifactContentEncodingV4,
            Bytes,
        )>,
    ) -> Vec<ArtifactInitialManifestV4> {
        let mut manifests = Vec::with_capacity(captures.len());
        for (index, (kind, content_type, content_encoding, body)) in
            captures.into_iter().enumerate()
        {
            manifests.push(
                app_state
                    .artifact_writer
                    .capture(
                        ArtifactCaptureRequestV4::try_new(
                            request_id,
                            kind,
                            content_type,
                            content_encoding,
                            body,
                            1_700_000_010_000 + index as i64,
                        )
                        .expect("Artifact capture fixture should be valid"),
                    )
                    .resolve()
                    .await
                    .expect("Artifact capture fixture should resolve"),
            );
        }
        manifests.sort_by_key(|manifest| manifest.artifact_kind().canonical_order());
        let record = success_record_fixture(request_id, 1_700_000_009_000);
        let envelope = EvidenceEnvelopeV10::try_new(
            record.request_id.clone(),
            record,
            Vec::new(),
            manifests.clone(),
        )
        .expect("Artifact Evidence fixture should be valid");
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .expect("Artifact Evidence fixture should persist");
        manifests
    }

    async fn persist_partial_response_artifacts(
        app_state: &Arc<AppState>,
        request_id: &str,
        captures: Vec<(ArtifactKindV4, ArtifactPartialReasonV4, Bytes)>,
    ) -> Vec<ArtifactInitialManifestV4> {
        let mut manifests = Vec::with_capacity(captures.len());
        for (index, (kind, reason, body)) in captures.into_iter().enumerate() {
            let (mut session, handle) = app_state
                .artifact_writer
                .start_stream(
                    ArtifactStreamCaptureRequestV4::try_new(
                        request_id,
                        kind,
                        ArtifactContentTypeV4::Text,
                        ArtifactContentEncodingV4::Identity,
                        1_700_000_011_000 + index as i64,
                    )
                    .unwrap(),
                )
                .into_parts();
            session.try_append(body).unwrap();
            session.finish(ArtifactStreamFinalOutcomeV4::Partial(reason));
            manifests.push(handle.resolve().await.unwrap());
        }
        manifests.sort_by_key(|manifest| manifest.artifact_kind().canonical_order());
        let mut record = success_record_fixture(request_id, 1_700_000_010_500);
        record.stream_mode = RequestStreamMode::Streaming;
        record.actual_response_mode = ActualResponseMode::Streaming;
        record.outcome.visibility = ResponseVisibility::BodyStarted;
        let envelope = EvidenceEnvelopeV10::try_new(
            record.request_id.clone(),
            record,
            Vec::new(),
            manifests.clone(),
        )
        .unwrap();
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .unwrap();
        manifests
    }

    fn artifact_object_path(app_state: &AppState, manifest: &ArtifactInitialManifestV4) -> PathBuf {
        app_state
            .request_artifact_config
            .local_backend()
            .and_then(|local| local.root.as_ref())
            .expect("test Artifact root should be configured")
            .join(
                manifest
                    .object_key()
                    .expect("complete fixture should have an Object Key")
                    .as_str(),
            )
    }

    async fn assert_artifact_error(
        response: axum::response::Response,
        status: StatusCode,
        code: u16,
    ) {
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert_eq!(
            response.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        let body = json_body(response).await;
        assert_eq!(body["code"], code);
        assert!(body["code"].is_number());
        assert!(body["msg"].as_str().is_some_and(|msg| !msg.is_empty()));
        assert_eq!(body.as_object().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn http_cost_fact_history_and_rerate_errors_are_typed_and_safe() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-cost-fact.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "00000000-0000-0000-0000-000000000041";
        RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(request_id, 1_700_000_001_000),
        )
        .await
        .unwrap();

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/cost-facts"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["code"], 0);
        assert_eq!(body["data"]["request_id"], request_id);
        assert_eq!(body["data"]["latest"], Value::Null);
        assert_eq!(body["data"]["history"], json!([]));
        assert_eq!(body["data"]["reported"], Value::Null);
        assert_eq!(body["data"]["comparison"]["state"], "INCOMPARABLE");
        assert_eq!(body["data"]["comparison"]["reason"], "LOCAL_NOT_RATED");

        let response = send_json(
            &app_state,
            Method::POST,
            &format!("/request-records/{request_id}/cost-facts/rerate"),
            json!({"reason": "operator review"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(json_body(response).await["code"], 1516);

        for body in [
            json!({"reason": ""}),
            json!({"reason": "ok", "extra": true}),
        ] {
            let response = send_json(
                &app_state,
                Method::POST,
                &format!("/request-records/{request_id}/cost-facts/rerate"),
                body,
            )
            .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(json_body(response).await["code"], 1514);
        }

        for uri in [
            format!("/request-records/{request_id}/cost-facts?latest=true"),
            "/request-records/not-a-uuid/cost-facts".to_string(),
        ] {
            let response = send(&app_state, &uri).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(json_body(response).await["code"], 1514);
        }
        let response = send(
            &app_state,
            "/request-records/00000000-0000-0000-0000-000000000099/cost-facts",
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(json_body(response).await["code"], 1515);

        database
            .execute_sqlite_batch("ALTER TABLE cost_fact RENAME TO cost_fact_unavailable;")
            .await
            .unwrap();
        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/cost-facts"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = json_body(response).await;
        assert_eq!(body["code"], 1100);
        assert_eq!(body["msg"], "CostFact operation failed");
        assert_eq!(body.as_object().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn http_not_billable_rerate_returns_full_existing_history_without_append() {
        let database = TestDatabase::new_sqlite_default(
            "request-record-controller-cost-fact-not-billable.sqlite",
        )
        .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "00000000-0000-0000-0000-000000000042";
        let row = RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(request_id, 1_700_000_001_000),
        )
        .await
        .unwrap();
        let observation = UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens);
        let usage = UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact;
        let initial = rate_cost_fact(RatingEngineInput {
            trigger: RatingTrigger::Initial,
            reason: None,
            request_outcome: RatingRequestOutcome::Succeeded,
            usage: &usage,
            context: None,
        })
        .unwrap();
        assert_eq!(initial.status(), RatingStatus::NotBillable);
        CostFactRepository::append_initial(&database, row.record_id(), &initial)
            .await
            .unwrap();

        let response = send_json(
            &app_state,
            Method::POST,
            &format!("/request-records/{request_id}/cost-facts/rerate"),
            json!({"reason": "operator review"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["data"]["created"], false);
        assert_eq!(body["data"]["request_id"], request_id);
        assert_eq!(body["data"]["history"].as_array().unwrap().len(), 1);
        assert_eq!(body["data"]["latest"]["revision"], 1);
        assert_eq!(body["data"]["latest"]["fact"]["status"], "NOT_BILLABLE");
        assert_eq!(body["data"]["latest"]["fact"]["lines"], json!([]));
        assert_eq!(body["data"]["latest"]["fact"]["issues"], json!([]));
        assert_eq!(body["data"]["comparison"]["reason"], "LOCAL_NOT_RATED");
    }

    #[tokio::test]
    async fn cost_fact_router_has_no_legacy_bulk_override_or_mutating_history_routes() {
        let database = TestDatabase::new_sqlite_default(
            "request-record-controller-cost-fact-negative-routes.sqlite",
        )
        .await;
        let app_state = create_test_app_state(database).await;
        let request_id = "00000000-0000-0000-0000-000000000043";
        for (method, uri, expected) in [
            (Method::GET, "/cost", StatusCode::NOT_FOUND),
            (Method::GET, "/cost-catalog", StatusCode::NOT_FOUND),
            (
                Method::POST,
                &format!("/request-records/{request_id}/cost-facts/bulk"),
                StatusCode::NOT_FOUND,
            ),
            (
                Method::POST,
                &format!("/request-records/{request_id}/cost-facts/override"),
                StatusCode::NOT_FOUND,
            ),
            (
                Method::PUT,
                &format!("/request-records/{request_id}/cost-facts"),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
            (
                Method::DELETE,
                &format!("/request-records/{request_id}/cost-facts"),
                StatusCode::METHOD_NOT_ALLOWED,
            ),
        ] {
            let response = create_request_record_router()
                .with_state(Arc::clone(&app_state))
                .oneshot(
                    Request::builder()
                        .method(method.clone())
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{method} {uri}");
        }
    }

    #[test]
    fn artifact_accept_encoding_negotiation_is_explicit_and_bounded() {
        fn negotiate(value: Option<&str>) -> Result<ArtifactReadEncoding, RequestArtifactApiError> {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert(ACCEPT_ENCODING, HeaderValue::from_str(value).unwrap());
            }
            negotiate_artifact_encoding(&headers)
        }

        for value in [
            None,
            Some("gzip"),
            Some("gzip;q=0.2, identity;q=1"),
            Some("br, *;q=0.5"),
        ] {
            assert_eq!(negotiate(value), Ok(ArtifactReadEncoding::Gzip));
        }
        for value in [
            "br",
            "identity",
            "gzip;q=0",
            "gzip;q=0, identity;q=1",
            "*;q=0, identity;q=0.5",
            "gzip;q=0, identity;q=0",
            "*;q=0",
            "gzip;q=invalid, identity;q=0",
        ] {
            assert_eq!(
                negotiate(Some(value)),
                Err(RequestArtifactApiError::EncodingNotAcceptable)
            );
        }

        assert_eq!(
            [
                "downstream-request",
                "upstream-request",
                "upstream-response",
                "downstream-response",
            ]
            .map(parse_artifact_kind),
            ArtifactKindV4::ALL.map(Ok)
        );
        assert_eq!(
            parse_artifact_kind("response"),
            Err(RequestArtifactApiError::InvalidKind)
        );
    }

    #[test]
    fn artifact_metadata_backend_enum_accepts_local_s3_and_null_but_rejects_unknown() {
        assert_eq!(
            serde_json::to_value(Some(ArtifactStorageBackendV4::Local)).unwrap(),
            json!("LOCAL")
        );
        assert_eq!(
            serde_json::to_value(Some(ArtifactStorageBackendV4::S3)).unwrap(),
            json!("S3")
        );
        assert_eq!(
            serde_json::to_value(Option::<ArtifactStorageBackendV4>::None).unwrap(),
            Value::Null
        );
        assert!(
            serde_json::from_value::<ArtifactStorageBackendV4>(json!("UNKNOWN_BACKEND")).is_err()
        );
    }

    #[tokio::test]
    async fn artifact_metadata_is_canonical_bounded_and_never_exposes_locator_or_body() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-metadata.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "0a1cc9e5-12f7-45eb-a020-71a0b742fef0";
        let downstream = Bytes::from_static(br#"{"model":"safe"}"#);
        let upstream = Bytes::from_static(b"opaque-upstream");
        let upstream_response = Bytes::from_static(br#"{"id":"upstream-safe"}"#);
        let downstream_response = Bytes::from_static(br#"{"id":"downstream-safe"}"#);
        let manifests = persist_artifact_record(
            &app_state,
            request_id,
            vec![
                (
                    ArtifactKindV4::UpstreamRequest,
                    ArtifactContentTypeV4::Binary,
                    ArtifactContentEncodingV4::Other,
                    upstream,
                ),
                (
                    ArtifactKindV4::DownstreamRequest,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    downstream,
                ),
                (
                    ArtifactKindV4::DownstreamResponse,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    downstream_response,
                ),
                (
                    ArtifactKindV4::UpstreamResponse,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    upstream_response,
                ),
            ],
        )
        .await;

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/artifacts"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["code"], 0);
        assert_eq!(body["data"]["artifact_schema_version"], 4);
        assert_eq!(body["data"]["request_id"], request_id);
        assert_eq!(body["data"]["actual_response_mode"], "NON_STREAMING");
        assert_eq!(body["data"]["downstream_http_status"], 200);
        let artifacts = body["data"]["artifacts"].as_array().unwrap();
        assert_eq!(artifacts.len(), 4);
        assert_eq!(artifacts[0]["artifact_kind"], "DOWNSTREAM_REQUEST");
        assert_eq!(artifacts[1]["artifact_kind"], "UPSTREAM_REQUEST");
        assert_eq!(artifacts[2]["artifact_kind"], "UPSTREAM_RESPONSE");
        assert_eq!(artifacts[3]["artifact_kind"], "DOWNSTREAM_RESPONSE");
        assert_eq!(artifacts[0]["capture_outcome"], "COMPLETE");
        assert_eq!(artifacts[0]["partial_reason"], Value::Null);
        assert_eq!(artifacts[0]["object_state"], "PRESENT");
        assert_eq!(artifacts[0]["content_type"], "JSON");
        assert_eq!(artifacts[1]["content_encoding"], "OTHER");
        assert_eq!(artifacts[0]["last_verified_at"], Value::Null);
        let serialized = serde_json::to_string(&body).unwrap();
        for forbidden in [
            "object_key",
            "request_record_id",
            "record_id",
            "absolute_path",
            manifests[0].object_key().unwrap().as_str(),
            app_state
                .request_artifact_config
                .local_backend()
                .and_then(|local| local.root.as_ref())
                .unwrap()
                .to_str()
                .unwrap(),
            "safe",
            "opaque-upstream",
            "upstream-safe",
            "downstream-safe",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "metadata leaked forbidden value {forbidden}"
            );
        }

        assert_artifact_error(
            send(
                &app_state,
                "/request-records/1a1cc9e5-12f7-45eb-a020-71a0b742fef1/artifacts",
            )
            .await,
            StatusCode::NOT_FOUND,
            1302,
        )
        .await;
        assert_artifact_error(
            send(
                &app_state,
                &format!("/request-records/{request_id}/artifacts?include=body"),
            )
            .await,
            StatusCode::BAD_REQUEST,
            1001,
        )
        .await;
    }

    #[tokio::test]
    async fn artifact_runtime_projection_is_frozen_low_cardinality_and_rejects_queries() {
        let database =
            TestDatabase::new_sqlite_default("request-artifact-runtime-projection.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;

        let response = send(&app_state, "/request-artifacts/runtime").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["code"], 0);
        let data = body["data"].as_object().unwrap();
        let mut fields = data.keys().map(String::as_str).collect::<Vec<_>>();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "accepting",
                "artifact_schema_version",
                "backend",
                "backend_errors_by_class",
                "last_backend_error_class",
                "last_error_at",
                "last_recovery_at",
                "lifecycle",
            ]
        );
        assert_eq!(data["artifact_schema_version"], 4);
        assert_eq!(data["backend"], "LOCAL");
        assert_eq!(data["lifecycle"], "OPEN");
        assert_eq!(data["accepting"], true);
        let counts = data["backend_errors_by_class"].as_object().unwrap();
        assert_eq!(counts.len(), 14);
        assert!(counts.values().all(|count| count == 0));
        assert_eq!(data["last_backend_error_class"], Value::Null);

        let serialized = serde_json::to_string(&body).unwrap();
        for forbidden in [
            "endpoint_url",
            "bucket",
            "key_prefix",
            "object_key",
            "request_id",
            "content_sha256",
            "credential",
            "secret_access_key",
        ] {
            assert!(!serialized.contains(forbidden));
        }

        assert_artifact_error(
            send(&app_state, "/request-artifacts/runtime?include=details").await,
            StatusCode::BAD_REQUEST,
            1001,
        )
        .await;
    }

    #[tokio::test]
    async fn evidence_runtime_projection_is_bounded_low_cardinality_and_rejects_queries() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-runtime-projection.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let sequence = app_state.evidence_writer.allocate_submission_sequence();
        let request_id = RequestRecordId::parse("3a1cc9e5-12f7-45eb-a020-71a0b742fef3")
            .expect("runtime gap fixture request ID should be valid");
        app_state.evidence_writer.complete_freeze_gap(
            sequence,
            &request_id,
            EvidenceGapReason::WriterNotAccepting,
            EvidenceErrorCategory::Shutdown,
        );

        let response = send(&app_state, "/request-evidence/runtime").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["code"], 0);
        let data = body["data"].as_object().unwrap();
        let mut fields = data.keys().map(String::as_str).collect::<Vec<_>>();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "accepting",
                "admission_waiters",
                "admission_waiters_high_water",
                "already_persisted",
                "buffered_bytes",
                "buffered_bytes_high_water",
                "conflicts",
                "degraded",
                "enqueued",
                "evidence_schema_version",
                "finalizations_active",
                "finalizations_high_water",
                "gap_total",
                "gaps_by_reason",
                "in_flight",
                "in_flight_high_water",
                "inserted",
                "last_error_at",
                "last_recovery_at",
                "last_success_at",
                "lifecycle",
                "max_buffered_bytes",
                "notification_completed",
                "notification_deferred",
                "notification_failed",
                "notification_pending",
                "permanent_failures",
                "queue_capacity",
                "queue_depth",
                "queue_high_water",
                "retry_attempts",
                "retry_exhausted",
                "worker_panics",
            ]
        );
        assert_eq!(data["evidence_schema_version"], 10);
        assert_eq!(data["lifecycle"], "OPEN");
        assert_eq!(data["accepting"], true);
        assert_eq!(data["degraded"], true);
        assert_eq!(data["gap_total"], 1);
        let gaps = data["gaps_by_reason"].as_object().unwrap();
        assert_eq!(gaps.len(), EvidenceGapReason::ALL.len());
        assert_eq!(gaps["writer_not_accepting"], 1);
        assert_eq!(gaps["permanent_persistence_error"], 0);
        assert!(data["last_error_at"].as_i64().is_some());
        assert_eq!(data["last_recovery_at"], Value::Null);

        let serialized = serde_json::to_string(&body).unwrap();
        for forbidden in [
            request_id.as_str(),
            "request_id",
            "model_name",
            "endpoint_url",
            "base_url",
            "raw_cost",
            "amount_picos",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "runtime response leaked forbidden value {forbidden}"
            );
        }

        let invalid = send(&app_state, "/request-evidence/runtime?include=recent_gaps").await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        let invalid = json_body(invalid).await;
        assert_eq!(invalid["code"], 1001);
    }

    #[tokio::test]
    async fn artifact_content_always_streams_stored_gzip_with_safe_headers() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-content.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "2a1cc9e5-12f7-45eb-a020-71a0b742fef2";
        let body = Bytes::from(
            serde_json::to_vec(&serde_json::json!({
                "model": "artifact-test",
                "input": "x".repeat(160_000)
            }))
            .unwrap(),
        );
        let response_body = Bytes::from_static(br#"{"id":"response-artifact"}"#);
        let manifests = persist_artifact_record(
            &app_state,
            request_id,
            vec![
                (
                    ArtifactKindV4::DownstreamRequest,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    body.clone(),
                ),
                (
                    ArtifactKindV4::DownstreamResponse,
                    ArtifactContentTypeV4::Json,
                    ArtifactContentEncodingV4::Identity,
                    response_body.clone(),
                ),
            ],
        )
        .await;
        let content_uri =
            format!("/request-records/{request_id}/artifacts/downstream-request/content");

        let absent = send_with_headers(&app_state, &content_uri, &[]).await;
        assert_eq!(absent.status(), StatusCode::OK);
        assert_eq!(
            absent.headers().get(CONTENT_TYPE).unwrap(),
            "application/json"
        );
        assert_eq!(absent.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(
            absent.headers().get(CONTENT_LENGTH).unwrap(),
            manifests[0]
                .stored_size_bytes()
                .unwrap()
                .to_string()
                .as_str()
        );
        assert!(absent.headers().get("vary").is_none());
        assert!(absent.headers().get("accept-ranges").is_none());
        assert_eq!(absent.headers().get(CACHE_CONTROL).unwrap(), "no-store");
        assert_eq!(
            absent.headers().get(CONTENT_DISPOSITION).unwrap(),
            format!("attachment; filename=\"cyder-{request_id}-downstream-request.json\"").as_str()
        );
        let absent_body = to_bytes(absent.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            absent_body.len() as i64,
            manifests[0].stored_size_bytes().unwrap()
        );
        assert_eq!(decode_gzip(&absent_body), body);

        let gzip =
            send_with_headers(&app_state, &content_uri, &[("accept-encoding", "gzip")]).await;
        assert_eq!(gzip.status(), StatusCode::OK);
        assert_eq!(gzip.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(
            gzip.headers().get(CONTENT_LENGTH).unwrap(),
            manifests[0]
                .stored_size_bytes()
                .unwrap()
                .to_string()
                .as_str()
        );
        let stored_body = to_bytes(gzip.into_body(), usize::MAX).await.unwrap();
        assert_eq!(stored_body, absent_body);
        assert_eq!(decode_gzip(&stored_body), body);

        let response_content = send_with_headers(
            &app_state,
            &format!("/request-records/{request_id}/artifacts/downstream-response/content"),
            &[],
        )
        .await;
        assert_eq!(response_content.status(), StatusCode::OK);
        assert_eq!(
            response_content.headers().get(CONTENT_ENCODING).unwrap(),
            "gzip"
        );
        assert_eq!(
            response_content.headers().get(CONTENT_DISPOSITION).unwrap(),
            format!("attachment; filename=\"cyder-{request_id}-downstream-response.json\"")
                .as_str()
        );
        let response_content = to_bytes(response_content.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(decode_gzip(&response_content), response_body);

        let artifact = RequestRecordRepository::get_artifact_by_request_and_kind(
            &app_state.database,
            &RequestRecordId::parse(request_id).unwrap(),
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(artifact.object_state, ArtifactObjectStateV4::Present);
        assert!(artifact.last_verified_at.is_some());
        let refreshed_metadata = json_body(
            send(
                &app_state,
                &format!("/request-records/{request_id}/artifacts"),
            )
            .await,
        )
        .await;
        assert_eq!(
            refreshed_metadata["data"]["artifacts"][0]["last_verified_at"],
            artifact.last_verified_at.unwrap()
        );
    }

    #[tokio::test]
    async fn artifact_content_keeps_source_encoding_opaque_and_never_replays_it() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-opaque.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "3a1cc9e5-12f7-45eb-a020-71a0b742fef3";
        let opaque = Bytes::from_static(b"already-content-encoded-by-client");
        persist_artifact_record(
            &app_state,
            request_id,
            vec![(
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Gzip,
                opaque.clone(),
            )],
        )
        .await;
        let response = send_with_headers(
            &app_state,
            &format!("/request-records/{request_id}/artifacts/downstream-request/content"),
            &[],
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(CONTENT_TYPE).unwrap(),
            "application/octet-stream"
        );
        assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(
            decode_gzip(&to_bytes(response.into_body(), usize::MAX).await.unwrap()),
            opaque
        );
    }

    #[tokio::test]
    async fn partial_response_metadata_and_content_expose_complete_atomic_prefix() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-partial.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "3b1cc9e5-12f7-45eb-a020-71a0b742fef3";
        let upstream = Bytes::from_static(b"data: upstream-prefix\n\n");
        let downstream = Bytes::from_static(b"data: downstream-prefix\n\n");
        let manifests = persist_partial_response_artifacts(
            &app_state,
            request_id,
            vec![
                (
                    ArtifactKindV4::UpstreamResponse,
                    ArtifactPartialReasonV4::Timeout,
                    upstream,
                ),
                (
                    ArtifactKindV4::DownstreamResponse,
                    ArtifactPartialReasonV4::ClientCancelled,
                    downstream.clone(),
                ),
            ],
        )
        .await;

        let metadata = json_body(
            send(
                &app_state,
                &format!("/request-records/{request_id}/artifacts"),
            )
            .await,
        )
        .await;
        assert_eq!(metadata["data"]["artifact_schema_version"], 4);
        let artifacts = metadata["data"]["artifacts"].as_array().unwrap();
        assert_eq!(artifacts.len(), 2);
        assert_eq!(artifacts[0]["capture_outcome"], "PARTIAL");
        assert_eq!(artifacts[0]["partial_reason"], "TIMEOUT");
        assert_eq!(artifacts[0]["failure_code"], Value::Null);
        assert_eq!(artifacts[1]["capture_outcome"], "PARTIAL");
        assert_eq!(artifacts[1]["partial_reason"], "CLIENT_CANCELLED");

        let uri = format!("/request-records/{request_id}/artifacts/downstream-response/content");
        let response = send(&app_state, &uri).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert_eq!(
            response.headers().get(CONTENT_LENGTH).unwrap(),
            manifests[1]
                .stored_size_bytes()
                .unwrap()
                .to_string()
                .as_str()
        );
        let stored = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(decode_gzip(&stored), downstream);

        assert_artifact_error(
            send_with_headers(&app_state, &uri, &[("accept-encoding", "identity")]).await,
            StatusCode::NOT_ACCEPTABLE,
            1307,
        )
        .await;
    }

    #[tokio::test]
    async fn artifact_content_maps_all_preflight_failures_to_numeric_safe_errors() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-errors.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let stage_request_id = "4a1cc9e5-12f7-45eb-a020-71a0b742fef4";
        RequestRecordRepository::insert(
            &app_state.database,
            &models_list_record_fixture(stage_request_id, 1_700_000_020_000),
        )
        .await
        .unwrap();
        let stage_uri =
            format!("/request-records/{stage_request_id}/artifacts/downstream-request/content");

        assert_artifact_error(
            send(
                &app_state,
                "/request-records/invalid/artifacts/downstream-request/content",
            )
            .await,
            StatusCode::BAD_REQUEST,
            1001,
        )
        .await;

        for kind in ["upstream-response", "downstream-response"] {
            assert_artifact_error(
                send(
                    &app_state,
                    &format!("/request-records/{stage_request_id}/artifacts/{kind}/content"),
                )
                .await,
                StatusCode::NOT_FOUND,
                1303,
            )
            .await;
        }
        assert_artifact_error(
            send(
                &app_state,
                &format!("/request-records/{stage_request_id}/artifacts/response/content"),
            )
            .await,
            StatusCode::BAD_REQUEST,
            1301,
        )
        .await;

        let streaming_request_id = "5b1cc9e5-12f7-45eb-a020-71a0b742fef5";
        let mut streaming_record = success_record_fixture(streaming_request_id, 1_700_000_020_050);
        streaming_record.actual_response_mode = ActualResponseMode::Streaming;
        streaming_record.outcome.visibility = ResponseVisibility::BodyStarted;
        RequestRecordRepository::insert(&app_state.database, &streaming_record)
            .await
            .unwrap();
        for (kind, headers) in [
            ("upstream-response", vec![("range", "bytes=0-1")]),
            (
                "downstream-response",
                vec![("accept-encoding", "gzip;q=0, identity;q=0")],
            ),
        ] {
            assert_artifact_error(
                send_with_headers(
                    &app_state,
                    &format!("/request-records/{streaming_request_id}/artifacts/{kind}/content"),
                    &headers,
                )
                .await,
                StatusCode::SERVICE_UNAVAILABLE,
                1311,
            )
            .await;
        }
        assert_artifact_error(
            send(
                &app_state,
                &format!(
                    "/request-records/{streaming_request_id}/artifacts/downstream-request/content"
                ),
            )
            .await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;

        let inconsistent_request_id = "5c1cc9e5-12f7-45eb-a020-71a0b742fef5";
        RequestRecordRepository::insert(
            &app_state.database,
            &success_record_fixture(inconsistent_request_id, 1_700_000_020_075),
        )
        .await
        .unwrap();
        assert_artifact_error(
            send(
                &app_state,
                &format!(
                    "/request-records/{inconsistent_request_id}/artifacts/downstream-response/content"
                ),
            )
            .await,
            StatusCode::SERVICE_UNAVAILABLE,
            1311,
        )
        .await;
        assert_artifact_error(
            send(
                &app_state,
                &format!(
                    "/request-records/{inconsistent_request_id}/artifacts/upstream-response/content"
                ),
            )
            .await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;
        assert_artifact_error(
            send(
                &app_state,
                "/request-records/5a1cc9e5-12f7-45eb-a020-71a0b742fef5/artifacts/downstream-request/content",
            )
            .await,
            StatusCode::NOT_FOUND,
            1302,
        )
        .await;
        assert_artifact_error(
            send(&app_state, &stage_uri).await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;
        assert_artifact_error(
            send_with_headers(&app_state, &stage_uri, &[("range", "bytes=0-1")]).await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;
        assert_artifact_error(
            send_with_headers(
                &app_state,
                &stage_uri,
                &[("accept-encoding", "gzip;q=0, identity;q=0")],
            )
            .await,
            StatusCode::NOT_FOUND,
            1303,
        )
        .await;

        let failed_request_id = "6a1cc9e5-12f7-45eb-a020-71a0b742fef6";
        let failed_record = success_record_fixture(failed_request_id, 1_700_000_020_100);
        let failed_manifest =
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: failed_record.request_id.clone(),
                artifact_kind: ArtifactKindV4::DownstreamResponse,
                failure_code: ArtifactFailureCodeV4::WriterUnavailable,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: Some(12),
                captured_at: 1_700_000_020_101,
            })
            .unwrap();
        let failed_envelope = EvidenceEnvelopeV10::try_new(
            failed_record.request_id.clone(),
            failed_record,
            Vec::new(),
            vec![failed_manifest],
        )
        .unwrap();
        RequestRecordRepository::persist_envelope(&app_state.database, &failed_envelope)
            .await
            .unwrap();
        let failed_metadata = json_body(
            send(
                &app_state,
                &format!("/request-records/{failed_request_id}/artifacts"),
            )
            .await,
        )
        .await;
        let failed_metadata = &failed_metadata["data"]["artifacts"][0];
        assert_eq!(failed_metadata["capture_outcome"], "FAILED");
        assert_eq!(failed_metadata["failure_code"], "WRITER_UNAVAILABLE");
        assert_eq!(failed_metadata["object_state"], "NOT_CREATED");
        assert_eq!(failed_metadata["storage_format"], Value::Null);
        assert_eq!(failed_metadata["content_sha256"], Value::Null);
        assert_artifact_error(
            send_with_headers(
                &app_state,
                &format!(
                    "/request-records/{failed_request_id}/artifacts/downstream-response/content"
                ),
                &[("range", "bytes=0-1")],
            )
            .await,
            StatusCode::CONFLICT,
            1304,
        )
        .await;

        let missing_request_id = "7a1cc9e5-12f7-45eb-a020-71a0b742fef7";
        let missing_manifests = persist_artifact_record(
            &app_state,
            missing_request_id,
            vec![(
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                Bytes::from_static(b"missing-object"),
            )],
        )
        .await;
        fs::remove_file(artifact_object_path(&app_state, &missing_manifests[0])).unwrap();
        let missing_uri =
            format!("/request-records/{missing_request_id}/artifacts/downstream-request/content");
        assert_artifact_error(
            send_with_headers(&app_state, &missing_uri, &[("range", "bytes=0-1")]).await,
            StatusCode::RANGE_NOT_SATISFIABLE,
            1308,
        )
        .await;
        assert_artifact_error(
            send_with_headers(&app_state, &missing_uri, &[("accept-encoding", "identity")]).await,
            StatusCode::NOT_ACCEPTABLE,
            1307,
        )
        .await;
        assert_artifact_error(
            send(&app_state, &missing_uri).await,
            StatusCode::CONFLICT,
            1305,
        )
        .await;
        let missing = RequestRecordRepository::get_artifact_by_request_and_kind(
            &app_state.database,
            &RequestRecordId::parse(missing_request_id).unwrap(),
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(missing.object_state, ArtifactObjectStateV4::Missing);
        let missing_metadata = json_body(
            send(
                &app_state,
                &format!("/request-records/{missing_request_id}/artifacts"),
            )
            .await,
        )
        .await;
        assert_eq!(
            missing_metadata["data"]["artifacts"][0]["object_state"],
            "MISSING"
        );

        let storage_request_id = "8a1cc9e5-12f7-45eb-a020-71a0b742fef8";
        persist_artifact_record(
            &app_state,
            storage_request_id,
            vec![(
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                Bytes::from_static(b"storage-unavailable"),
            )],
        )
        .await;
        app_state.artifact_writer.close_and_drain().await;
        assert_artifact_error(
            send(
                &app_state,
                &format!(
                    "/request-records/{storage_request_id}/artifacts/downstream-request/content"
                ),
            )
            .await,
            StatusCode::SERVICE_UNAVAILABLE,
            1309,
        )
        .await;
    }

    #[tokio::test]
    async fn first_corrupt_artifact_read_is_an_incomplete_200_and_future_reads_are_1306() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-artifact-corrupt.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "9a1cc9e5-12f7-45eb-a020-71a0b742fef9";
        let manifests = persist_artifact_record(
            &app_state,
            request_id,
            vec![(
                ArtifactKindV4::DownstreamRequest,
                ArtifactContentTypeV4::Json,
                ArtifactContentEncodingV4::Identity,
                Bytes::from(vec![b'x'; 180_000]),
            )],
        )
        .await;
        let object_path = artifact_object_path(&app_state, &manifests[0]);
        let mut stored = fs::read(&object_path).unwrap();
        let corrupt_index = stored.len() / 2;
        stored[corrupt_index] ^= 0x5a;
        fs::write(&object_path, stored).unwrap();
        let uri = format!("/request-records/{request_id}/artifacts/downstream-request/content");

        let first = send_with_headers(&app_state, &uri, &[("accept-encoding", "gzip")]).await;
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(first.headers().get(CONTENT_ENCODING).unwrap(), "gzip");
        assert!(to_bytes(first.into_body(), usize::MAX).await.is_err());
        let corrupt = RequestRecordRepository::get_artifact_by_request_and_kind(
            &app_state.database,
            &RequestRecordId::parse(request_id).unwrap(),
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(corrupt.object_state, ArtifactObjectStateV4::Corrupt);

        assert_artifact_error(
            send_with_headers(&app_state, &uri, &[("accept-encoding", "gzip")]).await,
            StatusCode::CONFLICT,
            1306,
        )
        .await;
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
            "known_token_lower_bound_min": 50,
            "known_token_lower_bound_max": 60,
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
            (
                filters.known_token_lower_bound_min,
                filters.known_token_lower_bound_max,
            ),
            (Some(50), Some(60))
        );
        assert_eq!(query.cursor.as_deref(), Some("opaque"));
        assert_eq!(query.limit, Some(90));

        for retired in [
            json!({"page": 1}),
            json!({"page_size": 50}),
            json!({"search": "request"}),
            json!({"estimated_cost_nanos_min": 70}),
            json!({"estimated_cost_nanos_max": 80}),
            json!({"total_tokens_min": 50}),
            json!({"total_tokens_max": 60}),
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
        assert_eq!(item["outcome"]["actual_response_mode"], "NON_STREAMING");
        assert_eq!(item["outcome"]["downstream_http_status"], 200);
        assert_eq!(
            item["usage"],
            json!({
                "fact_present": true,
                "billability": "BILLABLE",
                "completeness": "PARTIAL",
                "finality": "NON_FINAL",
                "observed_total_tokens": null,
                "known_token_lower_bound": 0,
                "token_usage_gap": true,
            })
        );
        assert!(item.get("usage_summary").is_none());
        assert!(item.get("cost_summary").is_none());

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
    async fn http_usage_fact_contract_and_known_lower_bound_filter_are_exact() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-usage-fact.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "4a1cc9e5-12f7-45eb-a020-71a0b742fef4";
        let record = success_record_fixture(request_id, 1_700_000_000_400);
        let envelope = EvidenceEnvelopeV10::try_new_with_usage_fact(
            record.request_id.clone(),
            record,
            Some(complete_openai_usage_fact()),
            Vec::new(),
            Vec::new(),
        )
        .expect("UsageFact controller fixture should form a valid Envelope");
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .expect("UsageFact controller fixture should persist");

        let list = send(
            &app_state,
            "/request-records?known_token_lower_bound_min=15&known_token_lower_bound_max=15",
        )
        .await;
        assert_eq!(list.status(), StatusCode::OK);
        let list = json_body(list).await;
        let items = list["data"]["items"]
            .as_array()
            .expect("UsageFact list items should be an array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["identity"]["request_id"], request_id);
        assert_eq!(
            items[0]["usage"],
            json!({
                "fact_present": true,
                "billability": "BILLABLE",
                "completeness": "COMPLETE",
                "finality": "FINAL",
                "observed_total_tokens": 15,
                "known_token_lower_bound": 15,
                "token_usage_gap": false,
            })
        );
        assert!(items[0].get("usage_summary").is_none());

        let detail = send(&app_state, &format!("/request-records/{request_id}")).await;
        assert_eq!(detail.status(), StatusCode::OK);
        let detail = json_body(detail).await;
        assert_eq!(
            detail["data"]["usage_fact"],
            json!({
                "schema_version": 1,
                "billability": "BILLABLE",
                "completeness": "COMPLETE",
                "finality": "FINAL",
                "meters": {
                    "token_uncached_input": {"quantity": 7, "source": "DERIVED_EXACT"},
                    "token_cache_write": null,
                    "token_cache_read": {"quantity": 3, "source": "PROVIDER_REPORTED"},
                    "token_output": {"quantity": 5, "source": "PROVIDER_REPORTED"},
                    "request_count": {"quantity": 1, "source": "DERIVED_EXACT"},
                    "image_input_count": {"quantity": 0, "source": "DERIVED_EXACT"},
                    "image_output_count": {"quantity": 0, "source": "DERIVED_EXACT"},
                },
                "details": {
                    "reasoning_output_tokens": {"quantity": 2, "source": "PROVIDER_REPORTED"},
                    "image_input_tokens": null,
                    "image_output_tokens": null,
                },
                "derived": {
                    "total_input_tokens": 10,
                    "total_tokens": 15,
                    "known_token_lower_bound": 15,
                    "token_usage_gap": false,
                },
            })
        );
        assert!(detail["data"].get("usage_summary").is_none());

        let partial_request_id = "4b1cc9e5-12f7-45eb-a020-71a0b742fef4";
        let partial_record = success_record_fixture(partial_request_id, 1_700_000_000_401);
        let partial_envelope = EvidenceEnvelopeV10::try_new_with_usage_fact(
            partial_record.request_id.clone(),
            partial_record,
            Some(partial_openai_usage_fact()),
            Vec::new(),
            Vec::new(),
        )
        .expect("partial UsageFact controller fixture should form a valid Envelope");
        RequestRecordRepository::persist_envelope(&app_state.database, &partial_envelope)
            .await
            .expect("partial UsageFact controller fixture should persist");
        let partial = json_body(
            send(
                &app_state,
                &format!("/request-records/{partial_request_id}"),
            )
            .await,
        )
        .await;
        let partial = &partial["data"]["usage_fact"];
        assert_eq!(partial["completeness"], "PARTIAL");
        assert_eq!(partial["finality"], "NON_FINAL");
        assert_eq!(partial["meters"]["token_cache_write"], Value::Null);
        assert_eq!(
            partial["meters"]["token_cache_read"],
            json!({"quantity": null, "source": "UNAVAILABLE"})
        );
        assert_eq!(
            partial["details"]["reasoning_output_tokens"],
            json!({"quantity": null, "source": "UNAVAILABLE"})
        );
        assert_eq!(
            partial["derived"],
            json!({
                "total_input_tokens": null,
                "total_tokens": null,
                "known_token_lower_bound": 7,
                "token_usage_gap": true,
            })
        );

        let no_fact_request_id = "4c1cc9e5-12f7-45eb-a020-71a0b742fef4";
        RequestRecordRepository::insert(
            &app_state.database,
            &models_list_record_fixture(no_fact_request_id, 1_700_000_000_402),
        )
        .await
        .expect("no-Fact list fixture should insert");
        let no_fact = json_body(
            send(
                &app_state,
                &format!("/request-records?request_id={no_fact_request_id}"),
            )
            .await,
        )
        .await;
        assert_eq!(
            no_fact["data"]["items"][0]["usage"],
            json!({
                "fact_present": false,
                "billability": null,
                "completeness": null,
                "finality": null,
                "observed_total_tokens": null,
                "known_token_lower_bound": null,
                "token_usage_gap": false,
            })
        );

        assert_eq!(
            send(
                &app_state,
                "/request-records?known_token_lower_bound_min=16"
            )
            .await
            .status(),
            StatusCode::OK
        );
        assert!(
            json_body(
                send(
                    &app_state,
                    "/request-records?known_token_lower_bound_min=16"
                )
                .await
            )
            .await["data"]["items"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        for uri in [
            "/request-records?known_token_lower_bound_min=16&known_token_lower_bound_max=15",
            "/request-records?total_tokens_min=15",
            "/request-records?total_tokens_max=15",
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
                "identity".to_string(),
                "outcome".to_string(),
                "request".to_string(),
                "target".to_string(),
                "timing".to_string(),
                "upstream".to_string(),
                "usage_fact".to_string(),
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
        assert_eq!(data["outcome"]["actual_response_mode"], "NON_STREAMING");
        assert_eq!(data["outcome"]["downstream_http_status"], 200);
        assert_eq!(data["usage_fact"]["billability"], "BILLABLE");
        assert_eq!(data["usage_fact"]["completeness"], "PARTIAL");
        assert_eq!(data["usage_fact"]["finality"], "NON_FINAL");
        assert!(data.get("usage_summary").is_none());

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
        assert!(models["data"]["usage_fact"].is_null());
        assert!(models["data"].get("usage_summary").is_none());
        assert!(models["data"].get("cost_summary").is_none());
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

    #[tokio::test]
    async fn http_diagnostics_distinguishes_invalid_missing_and_empty_records() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-diagnostics-empty.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "af1cc9e5-12f7-45eb-a020-71a0b742fefa";
        RequestRecordRepository::insert(
            &app_state.database,
            &success_record_fixture(request_id, 1_700_000_001_000),
        )
        .await
        .expect("zero-diagnostic fixture should insert");

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/diagnostics"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(body["data"]["diagnostics_schema_version"], 3);
        assert_eq!(body["data"]["request_id"], request_id);
        assert_eq!(body["data"]["event_count"], 0);
        assert_eq!(body["data"]["has_truncation"], false);
        assert_eq!(body["data"]["events"], json!([]));
        assert_eq!(
            body["data"]["transform_context"],
            json!({
                "downstream_protocol": "OPENAI",
                "upstream_protocol": "OPENAI",
                "request_segment": {
                    "segment": "REQUEST",
                    "status": "NOT_REQUIRED"
                },
                "response_segment": {
                    "segment": "NON_STREAM_RESPONSE",
                    "status": "NOT_REQUIRED"
                }
            })
        );

        let unfrozen_request_id = "af1cc9e5-12f7-45eb-a020-71a0b742fef9";
        RequestRecordRepository::insert(
            &app_state.database,
            &parse_error_record_fixture(unfrozen_request_id, 1_700_000_001_001),
        )
        .await
        .expect("unfrozen diagnostic fixture should insert");
        let unfrozen = json_body(
            send(
                &app_state,
                &format!("/request-records/{unfrozen_request_id}/diagnostics"),
            )
            .await,
        )
        .await;
        assert_eq!(
            unfrozen["data"]["transform_context"],
            json!({
                "downstream_protocol": "OPENAI",
                "upstream_protocol": null,
                "request_segment": {
                    "segment": "REQUEST",
                    "status": "NOT_REACHED"
                },
                "response_segment": {
                    "segment": "NON_STREAM_RESPONSE",
                    "status": "NOT_REACHED"
                }
            })
        );

        assert_eq!(
            send(&app_state, "/request-records/not-a-uuid/diagnostics")
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(
                &app_state,
                "/request-records/AF1CC9E5-12F7-45EB-A020-71A0B742FEFA/diagnostics",
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            send(
                &app_state,
                "/request-records/bf1cc9e5-12f7-45eb-a020-71a0b742fefb/diagnostics",
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            send(
                &app_state,
                &format!("/request-records/{request_id}/diagnostics?limit=1"),
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn http_diagnostics_returns_bounded_ordered_typed_and_safe_union() {
        let database =
            TestDatabase::new_sqlite_default("request-record-controller-diagnostics-full.sqlite")
                .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "cf1cc9e5-12f7-45eb-a020-71a0b742fefc";
        let record = success_record_fixture(request_id, 1_700_000_001_100);
        let diagnostics = DiagnosticCollectorV3::full_contract_for_test(
            record.request_id.clone(),
            &"诊断目标.".repeat(256),
        )
        .into_events();
        assert_eq!(diagnostics.len(), MAX_DIAGNOSTIC_EVENTS_V3);
        let envelope = EvidenceEnvelopeV10::try_new(
            record.request_id.clone(),
            record,
            diagnostics,
            Vec::new(),
        )
        .expect("diagnostic controller fixture should be valid");
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .expect("diagnostic controller fixture should persist");

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/diagnostics"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        let data = &body["data"];
        assert_eq!(data["diagnostics_schema_version"], 3);
        assert_eq!(data["event_count"], 128);
        assert_eq!(data["has_truncation"], true);
        let events = data["events"]
            .as_array()
            .expect("events should be an array");
        assert_eq!(events.len(), 128);
        for (index, event) in events.iter().enumerate() {
            assert_eq!(event["sequence"], index + 1);
            assert_eq!(event["event_schema_version"], 3);
            assert!(event["detail"].is_object());
            assert!(event.get("event_id").is_none());
            assert!(event.get("detail_kind").is_none());
        }

        let kinds = events
            .iter()
            .map(|event| event["kind"].as_str().expect("kind should be text"))
            .collect::<std::collections::BTreeSet<_>>();
        for kind in [
            "ACL_ALLOWED",
            "SOURCE_SELECTED",
            "PATCH_EVALUATED",
            "PATCH_LAYER",
            "PATCH_CONFLICT",
            "PATCH_RULE_APPLIED",
            "PATCH_RULE_OVERRIDDEN",
            "GOVERNANCE_ADMITTED",
            "PROVIDER_KEY_SELECTED",
            "USAGE_OBSERVATION_DEGRADED",
            "TRANSFORM_SEGMENT_SUMMARIZED",
            "TRANSFORM_ISSUE_GROUPED",
            "COLLECTION_TRUNCATED",
        ] {
            assert!(kinds.contains(kind), "missing typed event kind {kind}");
        }
        let transform_summaries = events
            .iter()
            .filter(|event| event["kind"] == "TRANSFORM_SEGMENT_SUMMARIZED")
            .collect::<Vec<_>>();
        assert_eq!(transform_summaries.len(), 2);
        assert_eq!(
            transform_summaries
                .iter()
                .map(|event| event["detail"]["segment"].as_str().unwrap())
                .collect::<std::collections::BTreeSet<_>>(),
            ["REQUEST", "NON_STREAM_RESPONSE"].into_iter().collect()
        );
        for event in transform_summaries {
            assert_eq!(event["scope"], "TRANSFORM");
            assert!(event["detail"]["total_fact_count"].as_u64().unwrap() > 0);
            assert!(event["detail"]["internal_retained_count"].as_u64().unwrap() <= 32);
            assert!(
                event["detail"]["issue_group_retained_count"]
                    .as_u64()
                    .unwrap()
                    <= 33
            );
            assert!(event["detail"]["highest_outcome"].is_string());
        }
        let transform_issue = events
            .iter()
            .find(|event| event["kind"] == "TRANSFORM_ISSUE_GROUPED")
            .expect("grouped Transform Issue should be present");
        for field in [
            "segment",
            "phase",
            "semantic_unit",
            "outcome",
            "action",
            "reason_code",
            "occurrence_count",
            "first_internal_sequence",
            "failure_origin",
        ] {
            assert!(
                transform_issue["detail"].get(field).is_some(),
                "Transform Issue must expose typed field {field}"
            );
        }
        let patch_rule = events
            .iter()
            .find(|event| event["kind"] == "PATCH_RULE_APPLIED")
            .expect("applied Patch rule should be present");
        assert!(patch_rule["detail"]["target"].is_string());
        assert!(patch_rule["detail"]["target_truncated"].is_boolean());
        assert!(patch_rule["detail"]["target_original_bytes"].is_number());
        assert!(patch_rule["detail"].get("value").is_none());
        let usage_events = events
            .iter()
            .filter(|event| event["kind"] == "USAGE_OBSERVATION_DEGRADED")
            .collect::<Vec<_>>();
        assert_eq!(usage_events.len(), 6);
        for event in usage_events {
            assert_eq!(event["scope"], "USAGE");
            assert!(event["detail"]["reason"].is_string());
            assert_eq!(
                event["detail"]["affected_fields"]
                    .as_array()
                    .expect("affected Usage fields should be an array")
                    .len(),
                1,
            );
            assert!(event["detail"].get("quantity").is_none());
            assert!(event["detail"].get("raw_value").is_none());
        }
        let truncation = events.last().expect("truncation should be last");
        assert_eq!(truncation["kind"], "COLLECTION_TRUNCATED");
        assert_eq!(truncation["detail"]["limit"], 128);
        assert!(truncation["detail"]["omitted"].as_u64().unwrap() > 0);
        assert_eq!(
            data["transform_context"],
            json!({
                "downstream_protocol": "OPENAI",
                "upstream_protocol": "OPENAI",
                "request_segment": {
                    "segment": "REQUEST",
                    "status": "OBSERVED"
                },
                "response_segment": {
                    "segment": "NON_STREAM_RESPONSE",
                    "status": "OBSERVED"
                }
            })
        );

        let serialized = serde_json::to_string(data).expect("diagnostics should serialize");
        for forbidden in [
            "\"event_id\"",
            "\"record_id\"",
            "\"secret\"",
            "\"value\"",
            "\"description\"",
            "\"raw_error\"",
            "\"context\"",
            "safe_summary",
            "sha256",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "diagnostics exposed forbidden field {forbidden}"
            );
        }
    }

    #[test]
    fn diagnostics_api_and_event_schema_versions_are_independent_v3_constants() {
        assert_eq!(DIAGNOSTICS_API_SCHEMA_VERSION_V3, 3);
        assert_eq!(DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3, 3);
        let source = include_str!("request_record.rs");
        assert!(source.contains("diagnostics_schema_version: DIAGNOSTICS_API_SCHEMA_VERSION_V3"));
        let forbidden_reuse = [
            "diagnostics_schema_version: ",
            "DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3",
        ]
        .concat();
        assert!(!source.contains(&forbidden_reuse));
    }

    #[test]
    fn transform_context_status_matrix_is_conservative_and_does_not_compare_stage_ordinals() {
        let record = |downstream_protocol,
                      actual_response_mode,
                      upstream_protocol,
                      upstream_http_status,
                      terminal_stage| RequestDiagnosticRecordContext {
            downstream_protocol,
            actual_response_mode,
            upstream_protocol,
            upstream_http_status,
            terminal_stage,
        };
        let no_evidence = TransformSegmentEvidence::default();
        let summary = TransformSegmentEvidence {
            has_event: true,
            has_issue: false,
        };
        let issue = TransformSegmentEvidence {
            has_event: true,
            has_issue: true,
        };

        let early = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NotFormed,
            None,
            None,
            ExecutionStage::Parse,
        );
        assert_eq!(
            request_transform_status(&early, no_evidence),
            TransformSegmentStatusResponse::NotReached
        );
        assert_eq!(
            request_transform_status(&early, issue),
            TransformSegmentStatusResponse::Observed
        );
        let unknown = TransformContextResponse::try_new(&early, &[])
            .expect("unfrozen stream mode should have an explicit empty response context");
        assert_eq!(unknown.response_segment.segment, None);
        assert_eq!(
            unknown.response_segment.status,
            TransformSegmentStatusResponse::NotReached
        );

        let same_wire = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NonStreaming,
            Some(UpstreamProtocol::Openai),
            Some(200),
            ExecutionStage::DownstreamSend,
        );
        assert_eq!(
            request_transform_status(&same_wire, no_evidence),
            TransformSegmentStatusResponse::NotRequired
        );
        assert_eq!(
            response_transform_status(&same_wire, no_evidence),
            TransformSegmentStatusResponse::NotRequired
        );
        assert_eq!(
            request_transform_status(&same_wire, summary),
            TransformSegmentStatusResponse::Observed
        );

        let cross_wire = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::Streaming,
            Some(UpstreamProtocol::Anthropic),
            Some(200),
            ExecutionStage::DownstreamSend,
        );
        assert_eq!(
            request_transform_status(&cross_wire, no_evidence),
            TransformSegmentStatusResponse::EvidenceIncomplete
        );
        assert_eq!(
            response_transform_status(&cross_wire, no_evidence),
            TransformSegmentStatusResponse::EvidenceIncomplete
        );
        let cross_context = TransformContextResponse::try_new(&cross_wire, &[])
            .expect("cross-wire context should remain queryable when evidence is missing");
        assert_eq!(
            cross_context.response_segment.segment,
            Some(TransformSegmentV3::StreamResponse)
        );
        let ambiguous_cross_response = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NonStreaming,
            Some(UpstreamProtocol::Anthropic),
            Some(200),
            ExecutionStage::UpstreamResponse,
        );
        assert_eq!(
            response_transform_status(&ambiguous_cross_response, no_evidence),
            TransformSegmentStatusResponse::EvidenceIncomplete
        );

        let patch_terminal = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NotFormed,
            Some(UpstreamProtocol::Openai),
            None,
            ExecutionStage::Patch,
        );
        assert_eq!(
            request_transform_status(&patch_terminal, no_evidence),
            TransformSegmentStatusResponse::NotRequired
        );
        assert_eq!(
            response_transform_status(&patch_terminal, no_evidence),
            TransformSegmentStatusResponse::NotReached
        );

        for (upstream_http_status, terminal_stage) in [
            (None, ExecutionStage::Connect),
            (Some(503), ExecutionStage::UpstreamResponse),
            (Some(200), ExecutionStage::Connect),
        ] {
            let not_reached = record(
                DownstreamProtocol::Openai,
                ActualResponseMode::NonStreaming,
                Some(UpstreamProtocol::Anthropic),
                upstream_http_status,
                terminal_stage,
            );
            assert_eq!(
                response_transform_status(&not_reached, no_evidence),
                TransformSegmentStatusResponse::NotReached
            );
        }

        let request_terminal_gap = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NonStreaming,
            Some(UpstreamProtocol::Openai),
            None,
            ExecutionStage::Transform,
        );
        assert_eq!(
            request_transform_status(&request_terminal_gap, summary),
            TransformSegmentStatusResponse::EvidenceIncomplete
        );
        assert_eq!(
            request_transform_status(&request_terminal_gap, issue),
            TransformSegmentStatusResponse::Observed
        );
        let response_terminal_gap = record(
            DownstreamProtocol::Openai,
            ActualResponseMode::NonStreaming,
            Some(UpstreamProtocol::Openai),
            Some(200),
            ExecutionStage::Transform,
        );
        assert_eq!(
            response_transform_status(&response_terminal_gap, summary),
            TransformSegmentStatusResponse::EvidenceIncomplete
        );
        assert_eq!(
            response_transform_status(&response_terminal_gap, issue),
            TransformSegmentStatusResponse::Observed
        );
    }

    #[test]
    fn transform_response_segment_is_selected_only_from_actual_mode_and_event_evidence() {
        let record = |actual_response_mode| RequestDiagnosticRecordContext {
            downstream_protocol: DownstreamProtocol::Openai,
            actual_response_mode,
            upstream_protocol: Some(UpstreamProtocol::Anthropic),
            upstream_http_status: Some(200),
            terminal_stage: ExecutionStage::DownstreamSend,
        };
        let observed = TransformSegmentEvidence {
            has_event: true,
            has_issue: false,
        };
        let none = TransformSegmentEvidence::default();
        let presence = |non_stream_response, stream_response| TransformEventPresence {
            request: none,
            non_stream_response,
            stream_response,
        };

        let non_stream = response_transform_context(
            &record(ActualResponseMode::NonStreaming),
            presence(observed, none),
        )
        .expect("actual finite response should select finite Transform evidence");
        assert_eq!(
            non_stream.segment,
            Some(TransformSegmentV3::NonStreamResponse)
        );
        assert_eq!(non_stream.status, TransformSegmentStatusResponse::Observed);

        let stream = response_transform_context(
            &record(ActualResponseMode::Streaming),
            presence(none, observed),
        )
        .expect("actual SSE should select stream Transform evidence");
        assert_eq!(stream.segment, Some(TransformSegmentV3::StreamResponse));
        assert_eq!(stream.status, TransformSegmentStatusResponse::Observed);

        let not_formed = response_transform_context(
            &record(ActualResponseMode::NotFormed),
            presence(none, none),
        )
        .expect("no formed response and no event should be not reached");
        assert_eq!(not_formed.segment, None);
        assert_eq!(
            not_formed.status,
            TransformSegmentStatusResponse::NotReached
        );
        for (non_stream_evidence, stream_evidence, expected_segment) in [
            (observed, none, Some(TransformSegmentV3::NonStreamResponse)),
            (none, observed, Some(TransformSegmentV3::StreamResponse)),
        ] {
            let inferred = response_transform_context(
                &record(ActualResponseMode::NotFormed),
                presence(non_stream_evidence, stream_evidence),
            )
            .expect("one response event class should be the only safe inference");
            assert_eq!(inferred.segment, expected_segment);
            assert_eq!(inferred.status, TransformSegmentStatusResponse::Observed);
        }

        assert!(
            response_transform_context(
                &record(ActualResponseMode::NotFormed),
                presence(observed, observed),
            )
            .is_err(),
            "two response event classes are inconsistent"
        );
        assert!(
            response_transform_context(
                &record(ActualResponseMode::NonStreaming),
                presence(none, observed),
            )
            .is_err(),
            "finite actual mode cannot carry stream response evidence"
        );
        assert!(
            response_transform_context(
                &record(ActualResponseMode::Streaming),
                presence(observed, none),
            )
            .is_err(),
            "stream actual mode cannot carry finite response evidence"
        );
    }

    #[tokio::test]
    async fn http_diagnostics_ignores_stream_request_intent_for_finite_actual_response() {
        let database = TestDatabase::new_sqlite_default(
            "request-record-controller-diagnostics-actual-mode.sqlite",
        )
        .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "ce1cc9e5-12f7-45eb-a020-71a0b742fefc";
        let mut record = success_record_fixture(request_id, 1_700_000_001_050);
        record.stream_mode = RequestStreamMode::Streaming;
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        let diagnostics =
            DiagnosticCollectorV3::full_contract_for_test(record.request_id.clone(), "safe-target")
                .into_events();
        let envelope = EvidenceEnvelopeV10::try_new(
            record.request_id.clone(),
            record,
            diagnostics,
            Vec::new(),
        )
        .expect("actual-mode diagnostics fixture should be valid");
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .expect("actual-mode diagnostics fixture should persist");

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/diagnostics"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = json_body(response).await;
        assert_eq!(
            body["data"]["transform_context"]["response_segment"],
            json!({
                "segment": "NON_STREAM_RESPONSE",
                "status": "OBSERVED"
            })
        );
    }

    #[tokio::test]
    async fn http_diagnostics_fails_closed_when_a_typed_detail_is_missing() {
        let database = TestDatabase::new_sqlite_default(
            "request-record-controller-diagnostics-inconsistent.sqlite",
        )
        .await;
        let app_state = create_test_app_state(database.clone()).await;
        let request_id = "df1cc9e5-12f7-45eb-a020-71a0b742fefd";
        let record = success_record_fixture(request_id, 1_700_000_001_200);
        let diagnostics =
            DiagnosticCollectorV3::full_contract_for_test(record.request_id.clone(), "safe-target")
                .into_events();
        let envelope = EvidenceEnvelopeV10::try_new(
            record.request_id.clone(),
            record,
            diagnostics,
            Vec::new(),
        )
        .expect("inconsistent fixture should start valid");
        RequestRecordRepository::persist_envelope(&app_state.database, &envelope)
            .await
            .expect("inconsistent fixture should persist");
        let rows =
            RequestRecordRepository::get_diagnostic_rows_for_test(&app_state.database, request_id)
                .await
                .expect("diagnostic rows should load");
        let source_event_id = rows.sources[0].event_id;
        assert_eq!(
            RequestRecordRepository::delete_diagnostic_source_for_test(
                &app_state.database,
                source_event_id,
            )
            .await
            .expect("detail corruption fixture should delete"),
            1
        );

        let response = send(
            &app_state,
            &format!("/request-records/{request_id}/diagnostics"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = json_body(response).await;
        assert_eq!(body["code"], 0);
        assert_eq!(body["msg"], "Request diagnostics are inconsistent");
        assert!(body.get("data").is_none());
    }

    #[test]
    fn manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-request-record.openapi.yaml"
        ))
        .expect("manager RequestRecord OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.8"));
        assert_eq!(
            document["x-cyder-diagnostics-event-limit"].as_u64(),
            Some(128)
        );

        for path in [
            "/ai/manager/api/request-evidence/runtime",
            "/ai/manager/api/request-artifacts/runtime",
            "/ai/manager/api/request-records",
            "/ai/manager/api/request-records/{request_id}",
            "/ai/manager/api/request-records/{request_id}/cost-facts",
            "/ai/manager/api/request-records/{request_id}/diagnostics",
            "/ai/manager/api/request-records/{request_id}/artifacts",
            "/ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content",
        ] {
            assert!(document["paths"][path]["get"].is_mapping());
        }
        let operation_count = document["paths"]
            .as_mapping()
            .unwrap()
            .values()
            .map(|path| {
                path.as_mapping()
                    .unwrap()
                    .keys()
                    .filter_map(serde_yaml::Value::as_str)
                    .filter(|method| matches!(*method, "get" | "post" | "put" | "delete"))
                    .count()
            })
            .sum::<usize>();
        assert_eq!(operation_count, 9);
        let evidence_runtime_operation =
            &document["paths"]["/ai/manager/api/request-evidence/runtime"]["get"];
        assert_eq!(
            evidence_runtime_operation["operationId"].as_str(),
            Some("getRequestEvidenceRuntime")
        );
        assert!(evidence_runtime_operation.get("parameters").is_none());
        for status in ["200", "400", "401", "500", "503"] {
            assert!(evidence_runtime_operation["responses"][status].is_mapping());
        }
        let runtime = &document["components"]["schemas"]["RequestEvidenceRuntime"];
        assert_eq!(
            runtime["properties"]["evidence_schema_version"]["const"].as_u64(),
            Some(10)
        );
        assert_eq!(
            document["components"]["schemas"]["EvidenceGapReasonCounts"]["required"]
                .as_sequence()
                .unwrap()
                .len(),
            EvidenceGapReason::ALL.len()
        );
        let runtime_schema = serde_yaml::to_string(runtime).unwrap();
        for forbidden in [
            "request_id",
            "model_name",
            "endpoint_url",
            "base_url",
            "amount_picos",
            "recent_gaps",
            "raw_error",
        ] {
            assert!(!runtime_schema.contains(forbidden));
        }
        let cost_fact_operation =
            &document["paths"]["/ai/manager/api/request-records/{request_id}/cost-facts"]["get"];
        assert_eq!(
            cost_fact_operation["operationId"].as_str(),
            Some("getRequestRecordCostFacts")
        );
        assert!(cost_fact_operation.get("parameters").is_none());
        for status in ["200", "400", "401", "404", "500", "503"] {
            assert!(cost_fact_operation["responses"][status].is_mapping());
        }
        let rerate_operation = &document["paths"]["/ai/manager/api/request-records/{request_id}/cost-facts/rerate"]
            ["post"];
        assert_eq!(
            rerate_operation["operationId"].as_str(),
            Some("rerateRequestRecordCostFacts")
        );
        assert!(rerate_operation.get("parameters").is_none());
        for status in ["200", "400", "401", "404", "409", "500", "503"] {
            assert!(rerate_operation["responses"][status].is_mapping());
        }
        let reason =
            &document["components"]["schemas"]["RerateCostFactRequest"]["properties"]["reason"];
        assert_eq!(reason["minLength"].as_u64(), Some(1));
        assert_eq!(reason["maxLength"].as_u64(), Some(500));
        assert_eq!(
            document["components"]["schemas"]["CostFact"]["properties"]["schema_version"]["const"]
                .as_u64(),
            Some(1)
        );
        for amount_owner in ["MoneyPicos", "CostFactLine", "ReportedCostEvidence"] {
            assert!(
                document["components"]["schemas"][amount_owner]["properties"]["amount_picos"]
                    .is_mapping()
            );
        }
        assert_eq!(
            document["components"]["schemas"]["CostFact"]["properties"]["status"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            document["components"]["schemas"]["CostFactHistory"]["properties"]["history"]["type"]
                .as_str(),
            Some("array")
        );
        assert!(
            document["components"]["schemas"]["ReportedCostEvidence"]["properties"]["amount_picos"]
                ["type"]
                .as_sequence()
                .unwrap()
                .contains(&serde_yaml::Value::from("null"))
        );
        for snapshot in [
            "RatingContextSnapshot",
            "RateCardBindingSnapshot",
            "RateCardVersionSnapshot",
            "PromotionSnapshot",
        ] {
            assert!(document["components"]["schemas"][snapshot].is_mapping());
        }
        for child in ["CostFactLine", "CostFactIssue"] {
            assert!(document["components"]["schemas"][child].is_mapping());
        }
        let revision = &document["components"]["schemas"]["CostFactRevision"];
        for forbidden in ["id", "request_record_id"] {
            assert!(revision["properties"][forbidden].is_null());
        }
        assert_eq!(
            document["components"]["schemas"]["ReportedCostEvidence"]["properties"]
                ["raw_scalar"]["maxLength"]
                .as_u64(),
            Some(128)
        );
        assert_eq!(
            document["components"]["schemas"]["ReportedCostDetails"]["properties"]["json"]
                ["maxLength"]
                .as_u64(),
            Some(16_384)
        );
        let rerate_text = serde_yaml::to_string(rerate_operation).unwrap();
        for forbidden in ["batch", "job", "auto-rerate", "manual amount override"] {
            assert!(rerate_text.contains(forbidden));
        }
        for path in [
            "/ai/manager/api/cost",
            "/ai/manager/api/cost-catalog",
            "/ai/manager/api/request-records/{request_id}/cost-facts/bulk",
            "/ai/manager/api/request-records/{request_id}/cost-facts/override",
        ] {
            assert!(document["paths"][path].is_null());
        }
        let diagnostics_operation =
            &document["paths"]["/ai/manager/api/request-records/{request_id}/diagnostics"]["get"];
        assert_eq!(
            diagnostics_operation["operationId"].as_str(),
            Some("getRequestRecordDiagnostics")
        );
        assert!(diagnostics_operation.get("parameters").is_none());
        for status in ["200", "400", "401", "404", "500", "503"] {
            assert!(diagnostics_operation["responses"][status].is_mapping());
        }

        let metadata_operation =
            &document["paths"]["/ai/manager/api/request-records/{request_id}/artifacts"]["get"];
        assert_eq!(
            metadata_operation["operationId"].as_str(),
            Some("listRequestRecordArtifacts")
        );
        assert!(metadata_operation.get("parameters").is_none());
        assert_eq!(
            document["components"]["schemas"]["RequestArtifactList"]["properties"]
                ["artifacts"]["maxItems"]
                .as_u64(),
            Some(4)
        );
        assert_eq!(
            document["components"]["schemas"]["RequestArtifactList"]["properties"]
                ["artifact_schema_version"]["const"]
                .as_u64(),
            Some(4)
        );
        for field in ["actual_response_mode", "downstream_http_status"] {
            assert!(
                document["components"]["schemas"]["RequestArtifactList"]["properties"][field]
                    .is_mapping()
            );
            assert!(
                document["components"]["schemas"]["RequestRecordListItem"]["properties"]["outcome"]
                    ["properties"][field]
                    .is_mapping()
            );
            assert!(
                document["components"]["schemas"]["RequestRecordDetail"]["properties"]
                    ["outcome"]["properties"][field]
                    .is_mapping()
            );
        }
        let metadata_schema =
            serde_yaml::to_string(&document["components"]["schemas"]["RequestArtifactMetadata"])
                .unwrap();
        for required in ["PARTIAL", "partial_reason", "BODY_LIMIT_EXCEEDED"] {
            assert!(metadata_schema.contains(required));
        }
        for forbidden in [
            "object_key",
            "absolute_path",
            "request_record_id",
            "record_id",
        ] {
            assert!(!metadata_schema.contains(forbidden));
        }
        for backend in ["LOCAL", "S3"] {
            assert!(metadata_schema.contains(backend));
        }

        let runtime_operation =
            &document["paths"]["/ai/manager/api/request-artifacts/runtime"]["get"];
        assert_eq!(
            runtime_operation["operationId"].as_str(),
            Some("getRequestArtifactRuntime")
        );
        assert!(runtime_operation.get("parameters").is_none());
        let runtime_schema = &document["components"]["schemas"]["RequestArtifactRuntime"];
        assert_eq!(
            runtime_schema["additionalProperties"].as_bool(),
            Some(false)
        );
        assert_eq!(
            runtime_schema["properties"]["artifact_schema_version"]["const"].as_u64(),
            Some(4)
        );
        assert_eq!(
            runtime_schema["properties"]["backend"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<Vec<_>>(),
            ["LOCAL", "S3"]
        );
        let runtime_fields = runtime_schema["properties"]
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            runtime_fields,
            [
                "accepting",
                "artifact_schema_version",
                "backend",
                "backend_errors_by_class",
                "last_backend_error_class",
                "last_error_at",
                "last_recovery_at",
                "lifecycle",
            ]
            .into_iter()
            .collect()
        );
        let artifact_contract = serde_yaml::to_string(&serde_yaml::Value::Mapping(
            [
                (
                    serde_yaml::Value::String("runtime".to_string()),
                    runtime_schema.clone(),
                ),
                (
                    serde_yaml::Value::String("metadata".to_string()),
                    document["components"]["schemas"]["RequestArtifactMetadata"].clone(),
                ),
            ]
            .into_iter()
            .collect(),
        ))
        .unwrap();
        for forbidden in [
            "endpoint_url",
            "bucket",
            "key_prefix",
            "object_key",
            "request_id",
            "credential",
            "secret_access_key",
            "presigned",
        ] {
            assert!(!artifact_contract.contains(forbidden));
        }

        let content_operation = &document["paths"]["/ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content"]
            ["get"];
        assert_eq!(
            content_operation["operationId"].as_str(),
            Some("getRequestRecordArtifactContent")
        );
        assert_eq!(
            content_operation["x-cyder-first-corrupt-read"].as_str(),
            Some("incomplete-200-then-future-1306")
        );
        assert_eq!(
            document["x-cyder-artifact-integrity-tail-bytes"].as_u64(),
            Some(65_536)
        );
        for status in ["200", "400", "401", "404", "406", "409", "416", "503"] {
            assert!(content_operation["responses"][status].is_mapping());
        }
        let binary_responses = &content_operation["responses"]["200"]["content"];
        for media_type in ["application/json", "text/plain", "application/octet-stream"] {
            assert_eq!(
                binary_responses[media_type]["schema"]["format"].as_str(),
                Some("binary")
            );
        }
        let response_headers = &content_operation["responses"]["200"]["headers"];
        assert_eq!(
            response_headers["Content-Encoding"]["schema"]["const"].as_str(),
            Some("gzip")
        );
        assert!(response_headers.get("Vary").is_none());
        assert!(response_headers.get("Accept-Ranges").is_none());
        let error_codes = content_operation["x-cyder-error-codes"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_u64)
            .collect::<Vec<_>>();
        for code in (1301..=1311).filter(|code| *code != 1310) {
            assert!(error_codes.contains(&code));
        }
        assert!(!error_codes.contains(&1310));
        assert_eq!(
            document["components"]["securitySchemes"]["managerAccessToken"]["scheme"].as_str(),
            Some("bearer")
        );

        let schemas = &document["components"]["schemas"];
        let list_parameters =
            document["paths"]["/ai/manager/api/request-records"]["get"]["parameters"]
                .as_sequence()
                .expect("RequestRecord list parameters should be an array")
                .iter()
                .filter_map(|parameter| parameter["name"].as_str())
                .collect::<std::collections::BTreeSet<_>>();
        for required in ["known_token_lower_bound_min", "known_token_lower_bound_max"] {
            assert!(list_parameters.contains(required));
        }
        for retired in [
            "estimated_cost_nanos_min",
            "estimated_cost_nanos_max",
            "total_tokens_min",
            "total_tokens_max",
        ] {
            assert!(!list_parameters.contains(retired));
        }
        for schema_name in ["RequestRecordListItem", "RequestRecordDetail"] {
            assert!(
                schemas[schema_name]["properties"]
                    .get("cost_summary")
                    .is_none()
            );
        }
        assert!(schemas.get("CostSummary").is_none());
        assert!(schemas.get("UsageSummary").is_none());
        assert_eq!(
            schemas["RequestRecordListItem"]["properties"]["usage"]["$ref"].as_str(),
            Some("#/components/schemas/RequestRecordListUsage")
        );
        assert!(
            schemas["RequestRecordListItem"]["properties"]
                .get("usage_summary")
                .is_none()
        );
        assert!(
            schemas["RequestRecordDetail"]["properties"]
                .get("usage_summary")
                .is_none()
        );
        assert_eq!(
            schemas["UsageFact"]["properties"]["schema_version"]["const"],
            1
        );
        for (schema_name, fields) in [
            (
                "UsageMeters",
                &[
                    "token_uncached_input",
                    "token_cache_write",
                    "token_cache_read",
                    "token_output",
                    "request_count",
                    "image_input_count",
                    "image_output_count",
                ][..],
            ),
            (
                "UsageDetails",
                &[
                    "reasoning_output_tokens",
                    "image_input_tokens",
                    "image_output_tokens",
                ][..],
            ),
        ] {
            assert_eq!(schemas[schema_name]["additionalProperties"], false);
            assert_eq!(
                schemas[schema_name]["properties"]
                    .as_mapping()
                    .unwrap()
                    .keys()
                    .filter_map(serde_yaml::Value::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
                fields.iter().copied().collect()
            );
        }
        let serialized_document = serde_yaml::to_string(&document).unwrap();
        for retired in [
            "estimated_cost",
            "cost_catalog",
            "cost_snapshot",
            "DAILY_BUDGET",
            "MONTHLY_BUDGET",
            "usage_summary",
            "total_tokens_min",
            "total_tokens_max",
        ] {
            assert!(!serialized_document.contains(retired));
        }
        let diagnostic_union = &schemas["RequestDiagnosticEvent"];
        assert_eq!(diagnostic_union["oneOf"].as_sequence().unwrap().len(), 18);
        assert_eq!(
            diagnostic_union["discriminator"]["propertyName"].as_str(),
            Some("kind")
        );
        assert_eq!(
            diagnostic_union["discriminator"]["mapping"]
                .as_mapping()
                .unwrap()
                .len(),
            18
        );
        let expected_kinds = [
            "SOURCE_SELECTED",
            "SOURCE_SELECTION_FAILED",
            "ACL_ALLOWED",
            "ACL_DENIED",
            "GOVERNANCE_ADMITTED",
            "GOVERNANCE_REJECTED",
            "GOVERNANCE_FAILED",
            "PROVIDER_KEY_SELECTED",
            "PROVIDER_KEY_SELECTION_FAILED",
            "PATCH_EVALUATED",
            "PATCH_LAYER",
            "PATCH_RULE_APPLIED",
            "PATCH_RULE_OVERRIDDEN",
            "PATCH_CONFLICT",
            "TRANSFORM_SEGMENT_SUMMARIZED",
            "TRANSFORM_ISSUE_GROUPED",
            "USAGE_OBSERVATION_DEGRADED",
            "COLLECTION_TRUNCATED",
        ];
        let documented_kinds = schemas["DiagnosticEventKind"]["enum"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            documented_kinds,
            expected_kinds
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
        );
        assert_eq!(
            schemas["DiagnosticScope"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            [
                "SOURCE",
                "API_KEY_ACL",
                "API_KEY_GOVERNANCE",
                "PROVIDER_KEY",
                "REQUEST_PATCH",
                "TRANSFORM",
                "EVIDENCE",
                "USAGE",
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(
            schemas["TransformSegmentStatus"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            [
                "NOT_REACHED",
                "NOT_REQUIRED",
                "OBSERVED",
                "EVIDENCE_INCOMPLETE",
            ]
            .into_iter()
            .collect()
        );
        for (kind, event_schema, variant_schema, detail_schema) in [
            (
                "SOURCE_SELECTED",
                "SourceSelectedEvent",
                "SourceSelectedVariant",
                "SourceSelectedDetail",
            ),
            (
                "SOURCE_SELECTION_FAILED",
                "SourceSelectionFailedEvent",
                "SourceSelectionFailedVariant",
                "SourceSelectionFailedDetail",
            ),
            (
                "ACL_ALLOWED",
                "AclAllowedEvent",
                "AclAllowedVariant",
                "AclDecisionDetail",
            ),
            (
                "ACL_DENIED",
                "AclDeniedEvent",
                "AclDeniedVariant",
                "AclDecisionDetail",
            ),
            (
                "GOVERNANCE_ADMITTED",
                "GovernanceAdmittedEvent",
                "GovernanceAdmittedVariant",
                "EmptyDiagnosticDetail",
            ),
            (
                "GOVERNANCE_REJECTED",
                "GovernanceRejectedEvent",
                "GovernanceRejectedVariant",
                "GovernanceRejectedDetail",
            ),
            (
                "GOVERNANCE_FAILED",
                "GovernanceFailedEvent",
                "GovernanceFailedVariant",
                "GovernanceFailedDetail",
            ),
            (
                "PROVIDER_KEY_SELECTED",
                "ProviderKeySelectedEvent",
                "ProviderKeySelectedVariant",
                "ProviderKeySelectedDetail",
            ),
            (
                "PROVIDER_KEY_SELECTION_FAILED",
                "ProviderKeySelectionFailedEvent",
                "ProviderKeySelectionFailedVariant",
                "ProviderKeySelectionFailedDetail",
            ),
            (
                "PATCH_EVALUATED",
                "PatchEvaluatedEvent",
                "PatchEvaluatedVariant",
                "PatchEvaluatedDetail",
            ),
            (
                "PATCH_LAYER",
                "PatchLayerEvent",
                "PatchLayerVariant",
                "PatchLayerDetail",
            ),
            (
                "PATCH_RULE_APPLIED",
                "PatchRuleAppliedEvent",
                "PatchRuleAppliedVariant",
                "PatchRuleAppliedDetail",
            ),
            (
                "PATCH_RULE_OVERRIDDEN",
                "PatchRuleOverriddenEvent",
                "PatchRuleOverriddenVariant",
                "PatchRuleOverriddenDetail",
            ),
            (
                "PATCH_CONFLICT",
                "PatchConflictEvent",
                "PatchConflictVariant",
                "PatchConflictDetail",
            ),
            (
                "TRANSFORM_SEGMENT_SUMMARIZED",
                "TransformSegmentSummarizedEvent",
                "TransformSegmentSummarizedVariant",
                "TransformSegmentSummaryDetail",
            ),
            (
                "TRANSFORM_ISSUE_GROUPED",
                "TransformIssueGroupedEvent",
                "TransformIssueGroupedVariant",
                "TransformIssueDetail",
            ),
            (
                "USAGE_OBSERVATION_DEGRADED",
                "UsageObservationDegradedEvent",
                "UsageObservationDegradedVariant",
                "UsageObservationDegradedDetail",
            ),
            (
                "COLLECTION_TRUNCATED",
                "CollectionTruncatedEvent",
                "CollectionTruncatedVariant",
                "CollectionTruncatedDetail",
            ),
        ] {
            assert_eq!(
                diagnostic_union["discriminator"]["mapping"][kind].as_str(),
                Some(format!("#/components/schemas/{event_schema}").as_str())
            );
            assert_eq!(
                schemas[variant_schema]["properties"]["kind"]["const"].as_str(),
                Some(kind)
            );
            assert_eq!(
                schemas[variant_schema]["properties"]["detail"]["$ref"].as_str(),
                Some(format!("#/components/schemas/{detail_schema}").as_str())
            );
            assert_eq!(
                schemas[event_schema]["allOf"][1]["$ref"].as_str(),
                Some(format!("#/components/schemas/{variant_schema}").as_str())
            );
        }

        let timeline = &schemas["RequestDiagnosticTimeline"];
        assert_eq!(
            timeline["properties"]["diagnostics_schema_version"]["const"],
            3
        );
        assert_eq!(
            schemas["DiagnosticEventCommon"]["properties"]["event_schema_version"]["const"],
            3
        );
        assert_eq!(
            schemas["UsageObservationDegradedDetail"]["properties"]["affected_fields"]
                ["items"]["$ref"]
                .as_str(),
            Some("#/components/schemas/UsageField")
        );
        assert_eq!(
            schemas["UsageField"]["enum"].as_sequence().unwrap().len(),
            10
        );
        assert_eq!(timeline["properties"]["event_count"]["maximum"], 128);
        assert_eq!(timeline["properties"]["events"]["maxItems"], 128);
        assert_eq!(
            schemas["ResponseTransformSegmentContext"]["oneOf"]
                .as_sequence()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            schemas["ResponseTransformSegmentContext"]["oneOf"][0]["properties"]["segment"]["type"],
            "null"
        );
        assert_eq!(
            schemas["ResponseTransformSegmentContext"]["oneOf"][0]["properties"]["status"]["const"],
            "NOT_REACHED"
        );
        let timeline_required = timeline["required"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            timeline_required,
            [
                "diagnostics_schema_version",
                "request_id",
                "event_count",
                "has_truncation",
                "transform_context",
                "events",
            ]
            .into_iter()
            .collect()
        );
        for field in [
            "source_id",
            "model_id",
            "suffix",
            "suffix_truncated",
            "suffix_original_bytes",
            "executable",
            "relevant_layer_count",
            "applied_count",
            "overridden_count",
            "conflict_count",
            "failure",
        ] {
            assert!(
                schemas["PatchEvaluatedDetail"]["required"]
                    .as_sequence()
                    .unwrap()
                    .contains(&serde_yaml::Value::from(field)),
                "Patch evaluation must require {field}"
            );
        }
        for schema_name in [
            "DiagnosticEventCommon",
            "SourceSelectedDetail",
            "SourceSelectionFailedDetail",
            "AclDecisionDetail",
            "GovernanceRejectedDetail",
            "GovernanceFailedDetail",
            "ProviderKeySelectedDetail",
            "ProviderKeySelectionFailedDetail",
            "PatchEvaluatedDetail",
            "PatchLayerDetail",
            "PatchRuleCommon",
            "PatchConflictDetail",
            "TransformSegmentSummaryDetail",
            "TransformIssueDetail",
            "UsageObservationDegradedDetail",
            "RequestTransformSegmentContext",
            "ResponseTransformSegmentContext",
            "TransformContext",
            "CollectionTruncatedDetail",
            "RequestDiagnosticTimeline",
        ] {
            let schema = serde_yaml::to_string(&schemas[schema_name])
                .expect("diagnostic schema should serialize");
            for forbidden in [
                "event_id",
                "record_id",
                "secret",
                "value_json",
                "description",
                "raw_error",
                "free_form_context",
            ] {
                assert!(
                    !schema.to_ascii_lowercase().contains(forbidden),
                    "{schema_name} documents forbidden field {forbidden}"
                );
            }
        }
        for schema_name in ["TransformSegmentSummaryDetail", "TransformIssueDetail"] {
            let property_names = schemas[schema_name]["properties"]
                .as_mapping()
                .unwrap()
                .keys()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<Vec<_>>();
            for forbidden in [
                "payload",
                "hash",
                "safe_summary",
                "bytes",
                "body",
                "header",
                "sse",
                "raw_error",
                "context",
            ] {
                assert!(
                    property_names.iter().all(|name| !name.contains(forbidden)),
                    "{schema_name} documents forbidden property family {forbidden}"
                );
            }
        }
    }

    #[test]
    fn diagnostic_detail_json_shapes_are_exhaustive_typed_and_value_free() {
        use crate::{
            schema::enum_def::{RequestPatchOperation, RequestPatchPlacement},
            service::request_evidence::*,
            service::transform::{
                TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
                TransformReasonCode, TransformSemanticUnit,
            },
        };

        let text = || DiagnosticTextV1::new("safe.target");
        let cases: Vec<(DiagnosticDetailV3, &[&str])> = vec![
            (
                DiagnosticDetailV3::SourceSelected(SourceSelectedDetailV1 {
                    mode: SourceSelectionModeV1::InheritAll,
                    downstream_protocol: DownstreamProtocol::Openai,
                    reason: SourceSelectionReasonV1::ProtocolMatch,
                    source_id: 1,
                    total_count: 2,
                    eligible_count: 1,
                    protocol_match_count: 1,
                }),
                &[
                    "mode",
                    "downstream_protocol",
                    "reason",
                    "source_id",
                    "total_count",
                    "eligible_count",
                    "protocol_match_count",
                ],
            ),
            (
                DiagnosticDetailV3::SourceSelectionFailed(SourceSelectionFailedDetailV1 {
                    mode: SourceSelectionModeV1::Explicit,
                    downstream_protocol: DownstreamProtocol::Gemini,
                    failure: SourceSelectionFailureV1::NoProtocolMatch,
                    total_count: 2,
                    eligible_count: 1,
                    protocol_match_count: 0,
                }),
                &[
                    "mode",
                    "downstream_protocol",
                    "failure",
                    "total_count",
                    "eligible_count",
                    "protocol_match_count",
                ],
            ),
            (
                DiagnosticDetailV3::AclAllowed(AclDecisionDetailV1::default(AclEffectV1::Allow)),
                &["origin", "effect", "rule_id", "rule_scope"],
            ),
            (
                DiagnosticDetailV3::AclDenied(AclDecisionDetailV1::rule(
                    1,
                    AclRuleScopeV1::Model,
                    AclEffectV1::Deny,
                )),
                &["origin", "effect", "rule_id", "rule_scope"],
            ),
            (DiagnosticDetailV3::GovernanceAdmitted, &[]),
            (
                DiagnosticDetailV3::GovernanceRejected(GovernanceRejectedDetailV1 {
                    dimension: GovernanceDimensionV1::Rpm,
                    limit: 10,
                    observed: 11,
                    retry_after_ms: Some(1_000),
                }),
                &["dimension", "limit", "observed", "retry_after_ms"],
            ),
            (
                DiagnosticDetailV3::GovernanceFailed(GovernanceFailedDetailV1 {
                    failure: GovernanceFailureKindV1::RuntimeStateUnavailable,
                }),
                &["failure"],
            ),
            (
                DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                    strategy: ProviderKeySelectionStrategyV1::Queue,
                    eligible_count: 1,
                    provider_key_id: 2,
                }),
                &["strategy", "eligible_count", "provider_key_id"],
            ),
            (
                DiagnosticDetailV3::ProviderKeySelectionFailed(
                    ProviderKeySelectionFailedDetailV1 {
                        strategy: ProviderKeySelectionStrategyV1::Random,
                        eligible_count: 0,
                        failure: ProviderKeySelectionFailureV1::NoEnabledKey,
                    },
                ),
                &["strategy", "eligible_count", "failure"],
            ),
            (
                DiagnosticDetailV3::PatchEvaluated(PatchEvaluatedDetailV1 {
                    source_id: 1,
                    model_id: Some(2),
                    suffix: Some(text()),
                    executable: false,
                    relevant_layer_count: 2,
                    applied_count: 0,
                    overridden_count: 1,
                    conflict_count: 1,
                    failure: Some(PatchEvaluationFailureKindV1::Conflict),
                }),
                &[
                    "source_id",
                    "model_id",
                    "suffix",
                    "suffix_truncated",
                    "suffix_original_bytes",
                    "executable",
                    "relevant_layer_count",
                    "applied_count",
                    "overridden_count",
                    "conflict_count",
                    "failure",
                ],
            ),
            (
                DiagnosticDetailV3::PatchLayer(PatchLayerDetailV1 {
                    variant_id: 1,
                    origin: PatchVariantOriginV1::ModelSuffix,
                    status: PatchLayerStatusV1::Masked,
                    rule_count: 0,
                    enabled: false,
                    tombstone: true,
                }),
                &[
                    "variant_id",
                    "origin",
                    "status",
                    "rule_count",
                    "enabled",
                    "tombstone",
                ],
            ),
            (
                DiagnosticDetailV3::PatchRuleApplied(PatchRuleAppliedDetailV1 {
                    variant_id: 1,
                    rule_id: 2,
                    origin: PatchVariantOriginV1::SourceBase,
                    placement: RequestPatchPlacement::Body,
                    target: text(),
                    action: RequestPatchOperation::Set,
                    application_order: 1,
                }),
                &[
                    "variant_id",
                    "rule_id",
                    "origin",
                    "placement",
                    "target",
                    "target_truncated",
                    "target_original_bytes",
                    "action",
                    "application_order",
                ],
            ),
            (
                DiagnosticDetailV3::PatchRuleOverridden(PatchRuleOverriddenDetailV1 {
                    variant_id: 1,
                    rule_id: 2,
                    origin: PatchVariantOriginV1::ModelBase,
                    placement: RequestPatchPlacement::Query,
                    target: text(),
                    action: RequestPatchOperation::Remove,
                    effective_rule_id: 3,
                }),
                &[
                    "variant_id",
                    "rule_id",
                    "origin",
                    "placement",
                    "target",
                    "target_truncated",
                    "target_original_bytes",
                    "action",
                    "effective_rule_id",
                ],
            ),
            (
                DiagnosticDetailV3::PatchConflict(PatchConflictDetailV1 {
                    lower_variant_id: 1,
                    lower_rule_id: 2,
                    lower_origin: PatchVariantOriginV1::SourceBase,
                    higher_variant_id: 3,
                    higher_rule_id: 4,
                    higher_origin: PatchVariantOriginV1::ModelBase,
                    placement: RequestPatchPlacement::Body,
                    lower_target: text(),
                    higher_target: text(),
                    target_relation: PatchTargetRelationV1::Equal,
                }),
                &[
                    "lower_variant_id",
                    "lower_rule_id",
                    "lower_origin",
                    "higher_variant_id",
                    "higher_rule_id",
                    "higher_origin",
                    "placement",
                    "lower_target",
                    "lower_target_truncated",
                    "lower_target_original_bytes",
                    "higher_target",
                    "higher_target_truncated",
                    "higher_target_original_bytes",
                    "target_relation",
                ],
            ),
            (
                DiagnosticDetailV3::TransformSegmentSummarized(TransformSegmentSummaryDetailV3 {
                    segment: TransformSegmentV3::Request,
                    total_fact_count: 35,
                    internal_retained_count: 32,
                    internal_dropped_count: 3,
                    issue_group_retained_count: 1,
                    omitted_fatal_issue_fact_count: 0,
                    omitted_reject_issue_fact_count: 0,
                    omitted_major_loss_issue_fact_count: 0,
                    omitted_observation_degraded_issue_fact_count: 0,
                    omitted_minor_loss_issue_fact_count: 2,
                    passthrough_count: 32,
                    lossless_count: 0,
                    controlled_loss_minor_count: 3,
                    controlled_loss_major_count: 0,
                    explicit_reject_count: 0,
                    fatal_error_count: 0,
                    observation_degraded_count: 0,
                    highest_outcome: TransformOutcomeKind::ControlledLossMinor,
                }),
                &[
                    "segment",
                    "total_fact_count",
                    "internal_retained_count",
                    "internal_dropped_count",
                    "issue_group_retained_count",
                    "omitted_fatal_issue_fact_count",
                    "omitted_reject_issue_fact_count",
                    "omitted_major_loss_issue_fact_count",
                    "omitted_observation_degraded_issue_fact_count",
                    "omitted_minor_loss_issue_fact_count",
                    "passthrough_count",
                    "lossless_count",
                    "controlled_loss_minor_count",
                    "controlled_loss_major_count",
                    "explicit_reject_count",
                    "fatal_error_count",
                    "observation_degraded_count",
                    "highest_outcome",
                ],
            ),
            (
                DiagnosticDetailV3::TransformIssueGrouped(TransformIssueDetailV3 {
                    segment: TransformSegmentV3::NonStreamResponse,
                    phase: TransformPhase::ResponseDecode,
                    semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                    outcome: TransformOutcomeKind::FatalError,
                    action: TransformAction::Terminate,
                    reason_code: TransformReasonCode::SourceDecodeFailed,
                    occurrence_count: 1,
                    first_internal_sequence: 34,
                    failure_origin: Some(TransformFailureOrigin::UpstreamPayload),
                }),
                &[
                    "segment",
                    "phase",
                    "semantic_unit",
                    "outcome",
                    "action",
                    "reason_code",
                    "occurrence_count",
                    "first_internal_sequence",
                    "failure_origin",
                ],
            ),
            (
                DiagnosticDetailV3::CollectionTruncated(CollectionTruncatedDetailV1 {
                    limit: 128,
                    observed: 129,
                    recorded: 127,
                    omitted: 2,
                    omitted_applied: 1,
                    omitted_overridden: 1,
                    omitted_conflict: 0,
                }),
                &[
                    "limit",
                    "observed",
                    "recorded",
                    "omitted",
                    "omitted_applied",
                    "omitted_overridden",
                    "omitted_conflict",
                ],
            ),
        ];
        assert_eq!(cases.len(), 17);

        for (detail, expected_fields) in cases {
            let kind = detail.kind().as_str();
            let value = serde_json::to_value(RequestDiagnosticDetailResponse(detail))
                .expect("typed diagnostic detail should serialize");
            let fields = value
                .as_object()
                .expect("typed detail should be an object")
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>();
            assert_eq!(
                fields,
                expected_fields
                    .iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<_>>(),
                "unexpected JSON shape for {kind}"
            );
            assert!(value.get("value").is_none(), "{kind} exposed Patch value");
            assert!(value.get("description").is_none());
            assert!(value.get("context").is_none());
            for forbidden in [
                "payload",
                "safe_summary",
                "sha256",
                "raw_error",
                "body",
                "header",
                "sse",
            ] {
                assert!(
                    value
                        .as_object()
                        .unwrap()
                        .keys()
                        .all(|field| !field.contains(forbidden)),
                    "{kind} exposed forbidden field family {forbidden}"
                );
            }
        }
    }
}
