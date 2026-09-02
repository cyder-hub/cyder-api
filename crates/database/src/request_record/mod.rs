use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use cyder_tools::log::error;
use diesel::prelude::*;
use diesel::upsert::excluded;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    DbResult,
    api_key_rollup::{
        _postgres_model as api_key_rollup_postgres_model,
        _sqlite_model as api_key_rollup_sqlite_model, NewApiKeyRollupDaily, NewApiKeyRollupMonthly,
        day_bucket_start, month_bucket_start,
    },
    cost_fact::{
        _postgres_model as cost_fact_postgres_model, _sqlite_model as cost_fact_sqlite_model,
        encode_aggregate as encode_cost_fact_aggregate,
    },
    credit::{
        _postgres_model as credit_postgres_model, _sqlite_model as credit_sqlite_model,
        CreditAccountRow, CreditBalanceProjectionRow, CreditSettlementRow, CreditTransactionRow,
    },
    credit_account::{
        CreditAccountRepositoryError, CreditAccountSnapshot, CreditProjectionSnapshot,
    },
    error::PersistenceError,
    fx::{
        _postgres_model as fx_postgres_model, _sqlite_model as fx_sqlite_model, FxRateFactRow,
        FxRateObservationRow,
    },
    reported_cost_evidence::{
        _postgres_model as reported_cost_postgres_model,
        _sqlite_model as reported_cost_sqlite_model,
        encode_row as encode_reported_cost_evidence_row,
    },
    request_artifact::{
        _postgres_model as artifact_postgres_model, _sqlite_model as artifact_sqlite_model,
        ArtifactLifecycleCursor, ArtifactLifecycleRecord, NewRequestArtifactRow,
        PersistedRequestArtifactV4, RequestArtifactRecordContext,
    },
    request_diagnostic::{
        self, _postgres_model as diagnostic_postgres_model,
        _sqlite_model as diagnostic_sqlite_model, MappedRequestDiagnosticDetail,
        MappedRequestDiagnosticEvent, RequestDiagnosticDetailRows, RequestDiagnosticRecordContext,
        RequestDiagnosticTimeline, reconstruct_request_diagnostics,
    },
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    usage_fact::{
        _postgres_model as usage_fact_postgres_model, _sqlite_model as usage_fact_sqlite_model,
        UsageFactRepository, encode_row as encode_usage_fact_row,
    },
};

mod envelope_postgres_model {
    pub(super) use super::{
        api_key_rollup_postgres_model::*, artifact_postgres_model::*, cost_fact_postgres_model::*,
        credit_postgres_model::*, diagnostic_postgres_model::*, fx_postgres_model::*,
        reported_cost_postgres_model::*, usage_fact_postgres_model::*,
    };
}

mod envelope_sqlite_model {
    pub(super) use super::{
        api_key_rollup_sqlite_model::*, artifact_sqlite_model::*, cost_fact_sqlite_model::*,
        credit_sqlite_model::*, diagnostic_sqlite_model::*, fx_sqlite_model::*,
        reported_cost_sqlite_model::*, usage_fact_sqlite_model::*,
    };
}
use {
    crate::db_object_no_default,
    crate::schema::db_enum::{
        DbActualResponseMode, DbDownstreamProtocol, DbExecutionStage, DbNullableUpstreamProtocol,
        DbRequestOperation, DbRequestRecordStatus, DbRequestStreamMode, DbResponseVisibility,
        DbUpstreamProtocol,
    },
    cyder_domain::credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
    },
    cyder_domain::enums::{
        ActualResponseMode, CreditAccountStatus, CreditTransactionKind, DownstreamProtocol,
        ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProfileType,
        UpstreamProtocol,
    },
    cyder_domain::{
        logical_model::{RequestedModelNamespace, RequestedModelVariant},
        request_evidence::{
            ArtifactCaptureOutcomeV4, ArtifactKindV4, ArtifactObjectStateV4,
            ArtifactStorageBackendV4, BillingContextSnapshot, EvidenceEnvelopePayload,
            EvidenceErrorCategory, RequestRecord as DomainRequestRecord, RequestRecordId,
            TransformAction, TransformFailureOrigin, TransformReasonCode, TransformSegmentV3,
            UrlSnapshot,
        },
        transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
        usage::UsageFact,
    },
};

const CURSOR_VERSION: u8 = 2;
const DEFAULT_LIST_LIMIT: i64 = 50;
const MAX_LIST_LIMIT: i64 = 200;
const CREDIT_ACCOUNT_LOCK_NAMESPACE: i64 = 0x4352_4544_4143_0000;

#[derive(QueryableByName)]
struct CreditAccountLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    id: i64,
}

db_object_no_default! {
    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    #[diesel(primary_key(record_id))]
    pub struct RequestRecordParentRow {
        record_id: i64,
        pub request_id: String,
        pub client_request_id: Option<String>,
        pub api_key_id: i64,
        pub api_key_name: String,
        pub api_key_prefix: String,
        pub api_key_last4: String,
        pub client_ip: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestOperation)]
        pub operation: RequestOperation,
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        pub downstream_protocol: DownstreamProtocol,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        pub stream_mode: RequestStreamMode,
        pub downstream_method: String,
        pub requested_model_name: Option<String>,
        pub base_requested_model_name: Option<String>,
        pub resolved_patch_suffix: Option<String>,
        pub logical_model_id: Option<i64>,
        pub logical_model_name_snapshot: Option<String>,
        pub logical_model_revision: Option<i64>,
        pub provider_id: Option<i64>,
        pub provider_key: Option<String>,
        pub provider_name: Option<String>,
        pub model_id: Option<i64>,
        pub model_name: Option<String>,
        pub real_model_name: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableModelKind)]
        pub model_kind: Option<ModelKind>,
        pub source_id: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        pub source_profile_type: Option<UpstreamProfileType>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        pub upstream_protocol: Option<UpstreamProtocol>,
        pub source_selection_reason: Option<String>,
        pub provider_key_id: Option<i64>,
        pub provider_key_prefix: Option<String>,
        pub provider_key_last4: Option<String>,
        pub upstream_method: Option<String>,
        pub upstream_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        pub upstream_outcome: UpstreamOutcome,
        #[diesel(deserialize_as = crate::schema::db_enum::DbActualResponseMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbActualResponseMode)]
        pub actual_response_mode: ActualResponseMode,
        pub downstream_http_status: Option<i32>,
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
        pub error_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        pub timeout_phase: Option<TimeoutPhase>,
        pub retry_after_seconds: Option<i64>,
        pub error_summary: Option<String>,
        pub error_summary_truncated: Option<bool>,
        pub error_summary_original_bytes: Option<i64>,
        pub received_at: i64,
        pub completed_at: i64,
        pub persisted_at: i64,
        pub total_duration_ms: i64,
        pub upstream_request_sent_after_ms: Option<i64>,
        pub upstream_response_headers_after_ms: Option<i64>,
        pub upstream_first_body_chunk_after_ms: Option<i64>,
        pub first_response_body_after_ms: Option<i64>,
        pub first_token_after_ms: Option<i64>,
        pub max_upstream_response_idle_ms: Option<i64>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    pub struct NewRequestRecordRow {
        pub(crate) request_id: String,
        pub(crate) client_request_id: Option<String>,
        pub(crate) api_key_id: i64,
        pub(crate) api_key_name: String,
        pub(crate) api_key_prefix: String,
        pub(crate) api_key_last4: String,
        pub(crate) client_ip: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestOperation)]
        pub(crate) operation: RequestOperation,
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        pub(crate) downstream_protocol: DownstreamProtocol,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        pub(crate) stream_mode: RequestStreamMode,
        pub(crate) downstream_method: String,
        pub(crate) requested_model_name: Option<String>,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        pub(crate) logical_model_id: Option<i64>,
        pub(crate) logical_model_name_snapshot: Option<String>,
        pub(crate) logical_model_revision: Option<i64>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_key: Option<String>,
        pub(crate) provider_name: Option<String>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_name: Option<String>,
        pub(crate) real_model_name: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableModelKind)]
        pub(crate) model_kind: Option<ModelKind>,
        pub(crate) source_id: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        pub(crate) source_profile_type: Option<UpstreamProfileType>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        pub(crate) upstream_protocol: Option<UpstreamProtocol>,
        pub(crate) source_selection_reason: Option<String>,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) provider_key_prefix: Option<String>,
        pub(crate) provider_key_last4: Option<String>,
        pub(crate) upstream_method: Option<String>,
        pub(crate) upstream_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        pub(crate) upstream_outcome: UpstreamOutcome,
        #[diesel(deserialize_as = crate::schema::db_enum::DbActualResponseMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbActualResponseMode)]
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) downstream_http_status: Option<i32>,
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
        pub(crate) error_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableTimeoutPhase)]
        pub(crate) timeout_phase: Option<TimeoutPhase>,
        pub(crate) retry_after_seconds: Option<i64>,
        pub(crate) error_summary: Option<String>,
        pub(crate) error_summary_truncated: Option<bool>,
        pub(crate) error_summary_original_bytes: Option<i64>,
        pub(crate) received_at: i64,
        pub(crate) completed_at: i64,
        pub(crate) total_duration_ms: i64,
        pub(crate) upstream_request_sent_after_ms: Option<i64>,
        pub(crate) upstream_response_headers_after_ms: Option<i64>,
        pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
        pub(crate) first_response_body_after_ms: Option<i64>,
        pub(crate) first_token_after_ms: Option<i64>,
        pub(crate) max_upstream_response_idle_ms: Option<i64>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_record_url_snapshot)]
    #[diesel(primary_key(request_record_id))]
    pub struct RequestRecordUrlSnapshotRow {
        pub(crate) request_record_id: i64,
        pub(crate) downstream_request_url: Option<String>,
        pub(crate) downstream_request_url_truncated: Option<bool>,
        pub(crate) downstream_request_url_original_bytes: Option<i64>,
        pub(crate) source_base_url: Option<String>,
        pub(crate) source_base_url_truncated: Option<bool>,
        pub(crate) source_base_url_original_bytes: Option<i64>,
        pub(crate) upstream_request_url: Option<String>,
        pub(crate) upstream_request_url_truncated: Option<bool>,
        pub(crate) upstream_request_url_original_bytes: Option<i64>,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_record_url_snapshot)]
    pub struct NewRequestRecordUrlSnapshotRow {
        pub(crate) request_record_id: i64,
        pub(crate) downstream_request_url: Option<String>,
        pub(crate) downstream_request_url_truncated: Option<bool>,
        pub(crate) downstream_request_url_original_bytes: Option<i64>,
        pub(crate) source_base_url: Option<String>,
        pub(crate) source_base_url_truncated: Option<bool>,
        pub(crate) source_base_url_original_bytes: Option<i64>,
        pub(crate) upstream_request_url: Option<String>,
        pub(crate) upstream_request_url_truncated: Option<bool>,
        pub(crate) upstream_request_url_original_bytes: Option<i64>,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    pub struct RequestRecordListRow {
        record_id: i64,
        pub request_id: String,
        pub client_request_id: Option<String>,
        pub api_key_id: i64,
        pub api_key_name: String,
        pub api_key_prefix: String,
        pub api_key_last4: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestOperation)]
        pub operation: RequestOperation,
        #[diesel(deserialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbDownstreamProtocol)]
        pub downstream_protocol: DownstreamProtocol,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestStreamMode)]
        pub stream_mode: RequestStreamMode,
        pub requested_model_name: Option<String>,
        pub base_requested_model_name: Option<String>,
        pub resolved_patch_suffix: Option<String>,
        pub logical_model_id: Option<i64>,
        pub logical_model_name_snapshot: Option<String>,
        pub logical_model_revision: Option<i64>,
        pub provider_id: Option<i64>,
        pub provider_key: Option<String>,
        pub provider_name: Option<String>,
        pub model_id: Option<i64>,
        pub model_name: Option<String>,
        pub real_model_name: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableModelKind)]
        pub model_kind: Option<ModelKind>,
        pub source_id: Option<i64>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProfileType)]
        pub source_profile_type: Option<UpstreamProfileType>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        #[diesel(serialize_as = crate::schema::db_enum::DbNullableUpstreamProtocol)]
        pub upstream_protocol: Option<UpstreamProtocol>,
        pub source_selection_reason: Option<String>,
        pub provider_key_id: Option<i64>,
        pub provider_key_prefix: Option<String>,
        pub provider_key_last4: Option<String>,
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
        pub error_http_status: Option<i32>,
        pub upstream_http_status: Option<i32>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamOutcome)]
        pub upstream_outcome: UpstreamOutcome,
        #[diesel(deserialize_as = crate::schema::db_enum::DbActualResponseMode)]
        #[diesel(serialize_as = crate::schema::db_enum::DbActualResponseMode)]
        pub actual_response_mode: ActualResponseMode,
        pub downstream_http_status: Option<i32>,
        pub received_at: i64,
        pub completed_at: i64,
        pub total_duration_ms: i64,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_evidence_envelope_receipt)]
    #[diesel(primary_key(request_id))]
    pub struct RequestEvidenceEnvelopeReceiptRow {
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i32,
        pub(crate) content_sha256: String,
        pub(crate) diagnostic_event_count: i32,
        pub(crate) artifact_count: i32,
        pub(crate) usage_fact_present: bool,
        pub(crate) cost_fact_present: bool,
        pub(crate) credit_settlement_present: bool,
        pub(crate) credit_transaction_count: i32,
        pub(crate) persisted_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_evidence_envelope_receipt)]
    pub struct NewRequestEvidenceEnvelopeReceiptRow {
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i32,
        pub(crate) content_sha256: String,
        pub(crate) diagnostic_event_count: i32,
        pub(crate) artifact_count: i32,
        pub(crate) usage_fact_present: bool,
        pub(crate) cost_fact_present: bool,
        pub(crate) credit_settlement_present: bool,
        pub(crate) credit_transaction_count: i32,
        pub(crate) persisted_at: i64,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestRecordRow {
    record_id: i64,
    pub request_id: String,
    pub client_request_id: Option<String>,
    pub api_key_id: i64,
    pub api_key_name: String,
    pub api_key_prefix: String,
    pub api_key_last4: String,
    pub client_ip: Option<String>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub stream_mode: RequestStreamMode,
    pub downstream_method: String,
    pub downstream_request_url: Option<String>,
    pub downstream_request_url_truncated: Option<bool>,
    pub downstream_request_url_original_bytes: Option<i64>,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub logical_model_id: Option<i64>,
    pub logical_model_name_snapshot: Option<String>,
    pub logical_model_revision: Option<i64>,
    pub provider_id: Option<i64>,
    pub provider_key: Option<String>,
    pub provider_name: Option<String>,
    pub model_id: Option<i64>,
    pub model_name: Option<String>,
    pub real_model_name: Option<String>,
    pub model_kind: Option<ModelKind>,
    pub source_id: Option<i64>,
    pub source_profile_type: Option<UpstreamProfileType>,
    pub source_base_url: Option<String>,
    pub source_base_url_truncated: Option<bool>,
    pub source_base_url_original_bytes: Option<i64>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub source_selection_reason: Option<String>,
    pub provider_key_id: Option<i64>,
    pub provider_key_prefix: Option<String>,
    pub provider_key_last4: Option<String>,
    pub upstream_method: Option<String>,
    pub upstream_request_url: Option<String>,
    pub upstream_request_url_truncated: Option<bool>,
    pub upstream_request_url_original_bytes: Option<i64>,
    pub upstream_http_status: Option<i32>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<i32>,
    pub status: RequestRecordStatus,
    pub terminal_stage: ExecutionStage,
    pub visibility: ResponseVisibility,
    pub error_code: Option<String>,
    pub error_http_status: Option<i32>,
    pub timeout_phase: Option<TimeoutPhase>,
    pub retry_after_seconds: Option<i64>,
    pub error_summary: Option<String>,
    pub error_summary_truncated: Option<bool>,
    pub error_summary_original_bytes: Option<i64>,
    pub received_at: i64,
    pub completed_at: i64,
    pub persisted_at: i64,
    pub total_duration_ms: i64,
    pub upstream_request_sent_after_ms: Option<i64>,
    pub upstream_response_headers_after_ms: Option<i64>,
    pub upstream_first_body_chunk_after_ms: Option<i64>,
    pub first_response_body_after_ms: Option<i64>,
    pub first_token_after_ms: Option<i64>,
    pub max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct NewRequestRecordAggregate {
    parent: NewRequestRecordRow,
    urls: NewRequestRecordUrlSnapshotRow,
}

#[derive(Debug, Clone, Default)]
pub struct RequestRecordListFilters {
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub source_id: Option<i64>,
    pub provider_key_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<RequestedModelNamespace>,
    pub requested_model_variant: Option<RequestedModelVariant>,
    pub operation: Option<RequestOperation>,
    pub status: Option<RequestRecordStatus>,
    pub stream_mode: Option<RequestStreamMode>,
    pub downstream_protocol: Option<DownstreamProtocol>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub upstream_protocol_is_null: Option<bool>,
    pub terminal_stage: Option<ExecutionStage>,
    pub visibility: Option<ResponseVisibility>,
    pub error_code: Option<ProxyErrorCode>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub known_token_lower_bound_min: Option<i64>,
    pub known_token_lower_bound_max: Option<i64>,
    pub transform_outcome: Option<TransformDiagnosticOutcome>,
    pub transform_segment: Option<TransformSegmentV3>,
    pub transform_issue_outcome: Option<TransformIssueOutcome>,
    pub transform_action: Option<TransformAction>,
    pub transform_reason_code: Option<TransformReasonCode>,
    pub transform_failure_origin: Option<TransformFailureOrigin>,
    pub transform_failure_origin_is_null: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct RequestRecordListQuery {
    pub filters: RequestRecordListFilters,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct RequestRecordListPage {
    pub items: Vec<RequestRecordListRow>,
    pub usage_facts: BTreeMap<i64, UsageFact>,
    pub existing_logical_model_ids: BTreeSet<i64>,
    pub next_cursor: Option<String>,
}

impl NewRequestRecordAggregate {
    fn url_row(&self, request_record_id: i64) -> NewRequestRecordUrlSnapshotRow {
        let mut row = self.urls.clone();
        row.request_record_id = request_record_id;
        row
    }
}

impl RequestRecordRow {
    fn try_from_parts(
        parent: RequestRecordParentRow,
        urls: RequestRecordUrlSnapshotRow,
    ) -> Result<Self, PersistenceError> {
        if parent.record_id != urls.request_record_id {
            return Err(PersistenceError::DatabaseFatal(Some(
                "RequestRecord URL snapshot identity mismatch".to_string(),
            )));
        }
        Ok(Self {
            record_id: parent.record_id,
            request_id: parent.request_id,
            client_request_id: parent.client_request_id,
            api_key_id: parent.api_key_id,
            api_key_name: parent.api_key_name,
            api_key_prefix: parent.api_key_prefix,
            api_key_last4: parent.api_key_last4,
            client_ip: parent.client_ip,
            operation: parent.operation,
            downstream_protocol: parent.downstream_protocol,
            stream_mode: parent.stream_mode,
            downstream_method: parent.downstream_method,
            downstream_request_url: urls.downstream_request_url,
            downstream_request_url_truncated: urls.downstream_request_url_truncated,
            downstream_request_url_original_bytes: urls.downstream_request_url_original_bytes,
            requested_model_name: parent.requested_model_name,
            base_requested_model_name: parent.base_requested_model_name,
            resolved_patch_suffix: parent.resolved_patch_suffix,
            logical_model_id: parent.logical_model_id,
            logical_model_name_snapshot: parent.logical_model_name_snapshot,
            logical_model_revision: parent.logical_model_revision,
            provider_id: parent.provider_id,
            provider_key: parent.provider_key,
            provider_name: parent.provider_name,
            model_id: parent.model_id,
            model_name: parent.model_name,
            real_model_name: parent.real_model_name,
            model_kind: parent.model_kind,
            source_id: parent.source_id,
            source_profile_type: parent.source_profile_type,
            source_base_url: urls.source_base_url,
            source_base_url_truncated: urls.source_base_url_truncated,
            source_base_url_original_bytes: urls.source_base_url_original_bytes,
            upstream_protocol: parent.upstream_protocol,
            source_selection_reason: parent.source_selection_reason,
            provider_key_id: parent.provider_key_id,
            provider_key_prefix: parent.provider_key_prefix,
            provider_key_last4: parent.provider_key_last4,
            upstream_method: parent.upstream_method,
            upstream_request_url: urls.upstream_request_url,
            upstream_request_url_truncated: urls.upstream_request_url_truncated,
            upstream_request_url_original_bytes: urls.upstream_request_url_original_bytes,
            upstream_http_status: parent.upstream_http_status,
            upstream_outcome: parent.upstream_outcome,
            actual_response_mode: parent.actual_response_mode,
            downstream_http_status: parent.downstream_http_status,
            status: parent.status,
            terminal_stage: parent.terminal_stage,
            visibility: parent.visibility,
            error_code: parent.error_code,
            error_http_status: parent.error_http_status,
            timeout_phase: parent.timeout_phase,
            retry_after_seconds: parent.retry_after_seconds,
            error_summary: parent.error_summary,
            error_summary_truncated: parent.error_summary_truncated,
            error_summary_original_bytes: parent.error_summary_original_bytes,
            received_at: parent.received_at,
            completed_at: parent.completed_at,
            persisted_at: parent.persisted_at,
            total_duration_ms: parent.total_duration_ms,
            upstream_request_sent_after_ms: parent.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: parent.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: parent.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: parent.first_response_body_after_ms,
            first_token_after_ms: parent.first_token_after_ms,
            max_upstream_response_idle_ms: parent.max_upstream_response_idle_ms,
        })
    }
}

impl RequestRecordRow {
    pub const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub const fn status(&self) -> RequestRecordStatus {
        self.status
    }
}

impl RequestRecordListRow {
    pub const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub const fn logical_model_id(&self) -> Option<i64> {
        self.logical_model_id
    }
}

impl RequestRecordParentRow {
    pub const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub const fn status(&self) -> RequestRecordStatus {
        self.status
    }
}

pub struct RequestRecordRepository;

impl RequestRecordRow {
    /// Internal persistence identity used only by the writer/metrics boundary.
    pub const fn internal_record_id(&self) -> i64 {
        self.record_id
    }
}

mod artifact;
mod credit;
mod diagnostic;
mod error;
mod mapping;
mod persist;
mod query;

pub use error::{EvidenceConflictKind, EvidencePersistenceError, PersistOutcome};
#[cfg(any(test, feature = "test-support"))]
mod fixtures;
#[cfg(any(test, feature = "test-support"))]
pub use fixtures::{
    models_list_record_fixture, parse_error_record_fixture, success_record_fixture,
};
#[cfg(test)]
mod tests;
