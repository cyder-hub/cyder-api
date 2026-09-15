//! Bounded RequestRecord read models for the operator console.

use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ModelKind, RequestOperation,
    RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome,
    UpstreamProfileType, UpstreamProtocol,
};

use crate::db_object_no_default;

db_object_no_default! {
    /// The ordinary list projection contains only hot-row fields used by the list,
    /// its filters, cursor, or the following bounded batch lookups.
    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    pub struct RequestRecordListProjectionRow {
        pub(crate) record_id: i64,
        pub(crate) request_id: String,
        pub(crate) client_request_id: Option<String>,
        pub(crate) api_key_id: i64,
        pub(crate) api_key_version_id: i64,
        pub(crate) api_key_credential_id: i64,
        pub(crate) logical_model_id: Option<i64>,
        pub(crate) logical_model_version_id: Option<i64>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_version_id: Option<i64>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_version_id: Option<i64>,
        pub(crate) source_id: Option<i64>,
        pub(crate) source_version_id: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestOperation)]
        pub(crate) operation: RequestOperation,
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        pub(crate) downstream_protocol: DownstreamProtocol,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        pub(crate) upstream_protocol: Option<UpstreamProtocol>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        pub(crate) stream_mode: RequestStreamMode,
        pub(crate) requested_model_name: Option<String>,
        pub(crate) requested_model_namespace: String,
        pub(crate) requested_model_variant: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestRecordStatus)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestRecordStatus)]
        pub(crate) status: RequestRecordStatus,
        #[diesel(deserialize_as = crate::schema::db_enum::DbExecutionStage)]
        #[diesel(serialize_as = crate::schema::db_enum::DbExecutionStage)]
        pub(crate) terminal_stage: ExecutionStage,
        #[diesel(deserialize_as = crate::schema::db_enum::DbResponseVisibility)]
        #[diesel(serialize_as = crate::schema::db_enum::DbResponseVisibility)]
        pub(crate) visibility: ResponseVisibility,
        pub(crate) error_code: Option<String>,
        pub(crate) received_at: i64,
        pub(crate) persisted_at: i64,
        pub(crate) total_duration_ms: i64,
        pub(crate) upstream_request_sent_after_ms: Option<i64>,
        pub(crate) first_response_body_after_ms: Option<i64>,
        pub(crate) first_token_after_ms: Option<i64>,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestApiKeyHistory {
    pub id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub name: String,
    pub credential_id: i64,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestLogicalModelHistory {
    pub id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub public_name: String,
    pub exists: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestProviderHistory {
    pub id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub provider_key: String,
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestModelHistory {
    pub id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub model_kind: ModelKind,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestProviderCredentialHistory {
    pub id: i64,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestSourceHistory {
    pub id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub profile_type: UpstreamProfileType,
    pub upstream_protocol: UpstreamProtocol,
    pub provider_credential: Option<RequestProviderCredentialHistory>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestTargetHistory {
    pub provider: RequestProviderHistory,
    pub model: RequestModelHistory,
    pub source: Option<RequestSourceHistory>,
}

#[derive(Debug, Clone)]
pub(crate) struct RequestRecordHistory {
    pub(crate) api_key: RequestApiKeyHistory,
    pub(crate) logical_model: Option<RequestLogicalModelHistory>,
    pub(crate) target: Option<RequestTargetHistory>,
}

#[derive(Debug, Clone)]
pub(crate) struct RequestRecordListHttpFacts {
    pub(crate) base_requested_model_name: Option<String>,
    pub(crate) resolved_patch_suffix: Option<String>,
    pub(crate) upstream_outcome: UpstreamOutcome,
    pub(crate) actual_response_mode: ActualResponseMode,
    pub(crate) upstream_http_status: Option<i32>,
    pub(crate) downstream_http_status: Option<i32>,
    pub(crate) error_http_status: Option<i32>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestRecordListRow {
    record_id: i64,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub api_key_id: i64,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_public_name: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_version_no: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub model_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub source_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_key_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub completed_at: i64,
    pub request_id: String,
    pub client_request_id: Option<String>,
    pub api_key: RequestApiKeyHistory,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub stream_mode: RequestStreamMode,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub requested_model_namespace: String,
    pub requested_model_variant: String,
    pub logical_model: Option<RequestLogicalModelHistory>,
    pub target: Option<RequestTargetHistory>,
    pub status: RequestRecordStatus,
    pub terminal_stage: ExecutionStage,
    pub visibility: ResponseVisibility,
    pub error_code: Option<String>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub upstream_http_status: Option<i32>,
    pub downstream_http_status: Option<i32>,
    pub error_http_status: Option<i32>,
    pub received_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
}

impl RequestRecordListRow {
    pub(crate) fn from_parts(
        row: RequestRecordListProjectionRow,
        http: RequestRecordListHttpFacts,
        history: RequestRecordHistory,
    ) -> Self {
        #[cfg(feature = "test-support")]
        let test_logical_model = history.logical_model.clone();
        #[cfg(feature = "test-support")]
        let test_target = history.target.clone();
        Self {
            record_id: row.record_id,
            #[cfg(feature = "test-support")]
            api_key_id: history.api_key.id,
            #[cfg(feature = "test-support")]
            logical_model_id: test_logical_model.as_ref().map(|value| value.id),
            #[cfg(feature = "test-support")]
            logical_model_public_name: test_logical_model
                .as_ref()
                .map(|value| value.public_name.clone()),
            #[cfg(feature = "test-support")]
            logical_model_version_no: test_logical_model.as_ref().map(|value| value.version_no),
            #[cfg(feature = "test-support")]
            provider_id: test_target.as_ref().map(|value| value.provider.id),
            #[cfg(feature = "test-support")]
            model_id: test_target.as_ref().map(|value| value.model.id),
            #[cfg(feature = "test-support")]
            source_id: test_target
                .as_ref()
                .and_then(|value| value.source.as_ref())
                .map(|value| value.id),
            #[cfg(feature = "test-support")]
            provider_key_id: test_target
                .as_ref()
                .and_then(|value| value.source.as_ref())
                .and_then(|value| value.provider_credential.as_ref())
                .map(|value| value.id),
            #[cfg(feature = "test-support")]
            completed_at: row.received_at.saturating_add(row.total_duration_ms),
            request_id: row.request_id,
            client_request_id: row.client_request_id,
            api_key: history.api_key,
            operation: row.operation,
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            stream_mode: row.stream_mode,
            requested_model_name: row.requested_model_name,
            base_requested_model_name: http.base_requested_model_name,
            resolved_patch_suffix: http.resolved_patch_suffix,
            requested_model_namespace: row.requested_model_namespace,
            requested_model_variant: row.requested_model_variant,
            logical_model: history.logical_model,
            target: history.target,
            status: row.status,
            terminal_stage: row.terminal_stage,
            visibility: row.visibility,
            error_code: row.error_code,
            upstream_outcome: http.upstream_outcome,
            actual_response_mode: http.actual_response_mode,
            upstream_http_status: http.upstream_http_status,
            downstream_http_status: http.downstream_http_status,
            error_http_status: http.error_http_status,
            received_at: row.received_at,
            persisted_at: row.persisted_at,
            total_duration_ms: row.total_duration_ms,
            upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
            first_response_body_after_ms: row.first_response_body_after_ms,
            first_token_after_ms: row.first_token_after_ms,
        }
    }

    pub const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub fn logical_model_id(&self) -> Option<i64> {
        self.logical_model.as_ref().map(|value| value.id)
    }

    pub fn completed_at(&self) -> Option<i64> {
        self.received_at.checked_add(self.total_duration_ms)
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestRecordRow {
    record_id: i64,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub api_key_id: i64,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub api_key_name: String,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub api_key_prefix: String,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub api_key_last4: String,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_public_name: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub logical_model_version_no: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_key: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_name: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub model_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub model_name: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub real_model_name: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub model_kind: Option<ModelKind>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub source_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub source_profile_type: Option<UpstreamProfileType>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_key_id: Option<i64>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_key_prefix: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub provider_key_last4: Option<String>,
    #[cfg(feature = "test-support")]
    #[serde(skip_serializing)]
    pub completed_at: i64,
    pub request_id: String,
    pub client_request_id: Option<String>,
    pub api_key: RequestApiKeyHistory,
    pub logical_model: Option<RequestLogicalModelHistory>,
    pub target: Option<RequestTargetHistory>,
    pub provider_credential: Option<RequestProviderCredentialHistory>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub stream_mode: RequestStreamMode,
    pub requested_model_name: Option<String>,
    pub requested_model_namespace: String,
    pub requested_model_variant: String,
    pub status: RequestRecordStatus,
    pub terminal_stage: ExecutionStage,
    pub visibility: ResponseVisibility,
    pub error_code: Option<String>,
    pub received_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub evidence_schema_version: i32,
    pub client_ip: Option<String>,
    pub downstream_route_id: String,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub source_selection_reason: Option<String>,
    pub upstream_request_target: Option<String>,
    pub upstream_request_target_truncated: Option<bool>,
    pub upstream_request_target_original_bytes: Option<i64>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub upstream_http_status: Option<i32>,
    pub downstream_http_status: Option<i32>,
    pub error_http_status: Option<i32>,
    pub timeout_phase: Option<TimeoutPhase>,
    pub retry_after_seconds: Option<i64>,
    pub error_summary: Option<String>,
    pub error_summary_truncated: Option<bool>,
    pub error_summary_original_bytes: Option<i64>,
    pub upstream_request_sent_at: Option<i64>,
    pub upstream_response_headers_after_ms: Option<i64>,
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    pub max_upstream_response_idle_ms: Option<i64>,
}

impl RequestRecordRow {
    pub(crate) fn from_parts(
        parent: super::TerminalRequestRecordRow,
        detail: super::TerminalRequestRecordDetailRow,
        history: RequestRecordHistory,
    ) -> Self {
        let provider_credential = history
            .target
            .as_ref()
            .and_then(|target| target.source.as_ref())
            .and_then(|source| source.provider_credential.clone());
        #[cfg(feature = "test-support")]
        let test_api_key = history.api_key.clone();
        #[cfg(feature = "test-support")]
        let test_logical_model = history.logical_model.clone();
        #[cfg(feature = "test-support")]
        let test_target = history.target.clone();
        Self {
            record_id: parent.record_id,
            #[cfg(feature = "test-support")]
            api_key_id: test_api_key.id,
            #[cfg(feature = "test-support")]
            api_key_name: test_api_key.name,
            #[cfg(feature = "test-support")]
            api_key_prefix: test_api_key.key_prefix,
            #[cfg(feature = "test-support")]
            api_key_last4: test_api_key.key_last4,
            #[cfg(feature = "test-support")]
            logical_model_id: test_logical_model.as_ref().map(|value| value.id),
            #[cfg(feature = "test-support")]
            logical_model_public_name: test_logical_model
                .as_ref()
                .map(|value| value.public_name.clone()),
            #[cfg(feature = "test-support")]
            logical_model_version_no: test_logical_model.as_ref().map(|value| value.version_no),
            #[cfg(feature = "test-support")]
            provider_id: test_target.as_ref().map(|value| value.provider.id),
            #[cfg(feature = "test-support")]
            provider_key: test_target
                .as_ref()
                .map(|value| value.provider.provider_key.clone()),
            #[cfg(feature = "test-support")]
            provider_name: test_target
                .as_ref()
                .map(|value| value.provider.name.clone()),
            #[cfg(feature = "test-support")]
            model_id: test_target.as_ref().map(|value| value.model.id),
            #[cfg(feature = "test-support")]
            model_name: test_target
                .as_ref()
                .map(|value| value.model.public_name.clone()),
            #[cfg(feature = "test-support")]
            real_model_name: test_target
                .as_ref()
                .map(|value| value.model.upstream_model_name.clone()),
            #[cfg(feature = "test-support")]
            model_kind: test_target.as_ref().map(|value| value.model.model_kind),
            #[cfg(feature = "test-support")]
            source_id: test_target
                .as_ref()
                .and_then(|value| value.source.as_ref())
                .map(|value| value.id),
            #[cfg(feature = "test-support")]
            source_profile_type: test_target
                .as_ref()
                .and_then(|value| value.source.as_ref())
                .map(|value| value.profile_type),
            #[cfg(feature = "test-support")]
            provider_key_id: provider_credential.as_ref().map(|value| value.id),
            #[cfg(feature = "test-support")]
            provider_key_prefix: provider_credential
                .as_ref()
                .map(|value| value.key_prefix.clone()),
            #[cfg(feature = "test-support")]
            provider_key_last4: provider_credential
                .as_ref()
                .map(|value| value.key_last4.clone()),
            #[cfg(feature = "test-support")]
            completed_at: parent.received_at.saturating_add(parent.total_duration_ms),
            request_id: parent.request_id,
            client_request_id: parent.client_request_id,
            api_key: history.api_key,
            logical_model: history.logical_model,
            target: history.target,
            provider_credential,
            operation: parent.operation,
            downstream_protocol: parent.downstream_protocol,
            upstream_protocol: parent.upstream_protocol,
            stream_mode: parent.stream_mode,
            requested_model_name: parent.requested_model_name,
            requested_model_namespace: parent.requested_model_namespace,
            requested_model_variant: parent.requested_model_variant,
            status: parent.status,
            terminal_stage: parent.terminal_stage,
            visibility: parent.visibility,
            error_code: parent.error_code,
            received_at: parent.received_at,
            persisted_at: parent.persisted_at,
            total_duration_ms: parent.total_duration_ms,
            upstream_request_sent_after_ms: parent.upstream_request_sent_after_ms,
            first_response_body_after_ms: parent.first_response_body_after_ms,
            first_token_after_ms: parent.first_token_after_ms,
            evidence_schema_version: detail.evidence_schema_version,
            client_ip: detail.client_ip,
            downstream_route_id: detail.downstream_route_id,
            base_requested_model_name: detail.base_requested_model_name,
            resolved_patch_suffix: detail.resolved_patch_suffix,
            source_selection_reason: detail.source_selection_reason,
            upstream_request_target: detail.upstream_request_target,
            upstream_request_target_truncated: detail.upstream_request_target_truncated,
            upstream_request_target_original_bytes: detail.upstream_request_target_original_bytes,
            upstream_outcome: detail.upstream_outcome,
            actual_response_mode: detail.actual_response_mode,
            upstream_http_status: detail.upstream_http_status,
            downstream_http_status: detail.downstream_http_status,
            error_http_status: detail.error_http_status,
            timeout_phase: detail.timeout_phase,
            retry_after_seconds: detail.retry_after_seconds,
            error_summary: detail.error_summary,
            error_summary_truncated: detail.error_summary_truncated,
            error_summary_original_bytes: detail.error_summary_original_bytes,
            upstream_request_sent_at: detail.upstream_request_sent_at,
            upstream_response_headers_after_ms: detail.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: detail.upstream_first_body_chunk_after_ms,
            max_upstream_response_idle_ms: detail.max_upstream_response_idle_ms,
        }
    }

    pub const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub const fn internal_record_id(&self) -> i64 {
        self.record_id
    }

    pub const fn status(&self) -> RequestRecordStatus {
        self.status
    }

    pub fn completed_at(&self) -> Option<i64> {
        self.received_at.checked_add(self.total_duration_ms)
    }
}

/// Temporary hot-row projection retained for metrics and Cost Analysis callers
/// until their dedicated C4 tasks switch to their own projections.
pub type RequestRecordParentRow = super::TerminalRequestRecordRow;

/// The two USD persistence states are intentionally exposed separately:
/// `initial_payload` is the request-time capture (which may describe an
/// unavailable valuation), while `fact` exists only after a successful USD
/// conversion was atomically persisted.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RequestUsdEvidence {
    pub initial_payload: Option<crate::cost_usd::PersistedUsdInitialPayload>,
    pub fact: Option<crate::cost_usd::PersistedUsdCostFact>,
}
