//! Terminal RequestRecord hot row and required cold Detail mapping.

use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestOperation, RequestRecordStatus,
    RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProtocol,
};

use crate::db_object_no_default;

db_object_no_default! {
    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    #[diesel(primary_key(record_id))]
    pub struct TerminalRequestRecordRow {
        pub record_id: i64,
        pub request_id: String,
        pub client_request_id: Option<String>,
        pub api_key_id: i64,
        pub api_key_version_id: i64,
        pub api_key_credential_id: i64,
        pub logical_model_id: Option<i64>,
        pub logical_model_version_id: Option<i64>,
        pub provider_id: Option<i64>,
        pub provider_version_id: Option<i64>,
        pub model_id: Option<i64>,
        pub model_version_id: Option<i64>,
        pub provider_credential_id: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestOperation)]
        pub operation: RequestOperation,
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        pub downstream_protocol: DownstreamProtocol,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        pub upstream_protocol: Option<UpstreamProtocol>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        pub stream_mode: RequestStreamMode,
        pub requested_model_name: Option<String>,
        pub requested_model_namespace: String,
        pub requested_model_variant: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestRecordStatus)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestRecordStatus)]
        pub status: RequestRecordStatus,
        #[diesel(deserialize_as = crate::schema::db_enum::DbExecutionStage)]
        #[diesel(serialize_as = crate::schema::db_enum::DbExecutionStage)]
        pub terminal_stage: ExecutionStage,
        #[diesel(deserialize_as = crate::schema::db_enum::DbResponseVisibility)]
        #[diesel(serialize_as = crate::schema::db_enum::DbResponseVisibility)]
        pub visibility: ResponseVisibility,
        pub error_code: Option<String>,
        pub received_at: i64,
        pub persisted_at: i64,
        pub total_duration_ms: i64,
        pub upstream_request_sent_after_ms: Option<i64>,
        pub first_response_body_after_ms: Option<i64>,
        pub first_token_after_ms: Option<i64>,
        pub channel_snapshot_record_id: Option<i64>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    pub struct NewTerminalRequestRecordRow {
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
        pub(crate) provider_credential_id: Option<i64>,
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
        pub(crate) channel_snapshot_record_id: Option<i64>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_record_detail)]
    #[diesel(primary_key(request_record_id))]
    pub struct TerminalRequestRecordDetailRow {
        pub(crate) request_record_id: i64,
        pub(crate) evidence_schema_version: i32,
        pub(crate) evidence_content_sha256: Vec<u8>,
        pub(crate) client_ip: Option<String>,
        pub(crate) downstream_route_id: String,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        pub(crate) upstream_outcome: UpstreamOutcome,
        #[diesel(deserialize_as = crate::schema::db_enum::DbActualResponseMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbActualResponseMode)]
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) upstream_http_status: Option<i32>,
        pub(crate) downstream_http_status: Option<i32>,
        pub(crate) error_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        pub(crate) timeout_phase: Option<TimeoutPhase>,
        pub(crate) retry_after_seconds: Option<i64>,
        pub(crate) error_summary: Option<String>,
        pub(crate) error_summary_truncated: Option<bool>,
        pub(crate) error_summary_original_bytes: Option<i64>,
        pub(crate) upstream_request_sent_at: Option<i64>,
        pub(crate) upstream_response_headers_after_ms: Option<i64>,
        pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
        pub(crate) max_upstream_response_idle_ms: Option<i64>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_record_detail)]
    pub struct NewTerminalRequestRecordDetailRow {
        pub(crate) request_record_id: i64,
        pub(crate) evidence_schema_version: i32,
        pub(crate) evidence_content_sha256: Vec<u8>,
        pub(crate) client_ip: Option<String>,
        pub(crate) downstream_route_id: String,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        pub(crate) upstream_outcome: UpstreamOutcome,
        #[diesel(deserialize_as = crate::schema::db_enum::DbActualResponseMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbActualResponseMode)]
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) upstream_http_status: Option<i32>,
        pub(crate) downstream_http_status: Option<i32>,
        pub(crate) error_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        pub(crate) timeout_phase: Option<TimeoutPhase>,
        pub(crate) retry_after_seconds: Option<i64>,
        pub(crate) error_summary: Option<String>,
        pub(crate) error_summary_truncated: Option<bool>,
        pub(crate) error_summary_original_bytes: Option<i64>,
        pub(crate) upstream_request_sent_at: Option<i64>,
        pub(crate) upstream_response_headers_after_ms: Option<i64>,
        pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
        pub(crate) max_upstream_response_idle_ms: Option<i64>,
    }
    /// Immutable selected API, credential metadata, Patch identity and actual
    /// redacted target. The terminal writer owns its insertion transaction.
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_channel_api_snapshot)]
    #[diesel(primary_key(request_record_id))]
    #[diesel(treat_none_as_default_value = false)]
    pub struct RequestChannelApiSnapshotRow {
        pub(crate) request_record_id: i64,
        pub(crate) provider_id: i64,
        pub(crate) provider_version_id: i64,
        pub(crate) model_id: i64,
        pub(crate) model_version_id: i64,
        pub(crate) channel_type: String,
        pub(crate) api_id: String,
        pub(crate) request_contract: String,
        pub(crate) rules_version: i32,
        pub(crate) selection_reason: String,
        pub(crate) provider_credential_id: Option<i64>,
        pub(crate) credential_form: Option<String>,
        pub(crate) credential_key_prefix: Option<String>,
        pub(crate) credential_key_last4: Option<String>,
        pub(crate) patch_snapshot_schema_version: Option<i32>,
        pub(crate) patch_snapshot_payload: Option<String>,
        pub(crate) patch_snapshot_sha256: Option<Vec<u8>>,
        pub(crate) actual_upstream_method: Option<String>,
        pub(crate) actual_upstream_url: Option<String>,
        pub(crate) actual_upstream_url_truncated: Option<bool>,
        pub(crate) actual_upstream_url_original_bytes: Option<i64>,
        pub(crate) generation_api_policy_schema_version: Option<i32>,
        pub(crate) generation_api_policy_payload: Option<String>,
        pub(crate) generation_api_policy_sha256: Option<Vec<u8>>,
        pub(crate) generation_selection_schema_version: Option<i32>,
        pub(crate) generation_selection_payload: Option<String>,
        pub(crate) generation_selection_sha256: Option<Vec<u8>>,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct NewTerminalRequestRecordAggregate {
    pub(crate) parent: NewTerminalRequestRecordRow,
    pub(crate) detail: NewTerminalRequestRecordDetailRow,
    pub(crate) channel_api: Option<RequestChannelApiSnapshotRow>,
}
