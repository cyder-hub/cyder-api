use std::collections::BTreeMap;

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
use crate::{
    db_object_no_default,
    domain::credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
    },
    domain::{
        request_evidence::{
            ArtifactCaptureOutcomeV4, ArtifactKindV4, ArtifactObjectStateV4,
            ArtifactStorageBackendV4, BillingContextSnapshot, EvidenceEnvelopeV11,
            EvidenceErrorCategory, RequestRecord as DomainRequestRecord, RequestRecordId,
            UrlSnapshot,
        },
        usage::UsageFact,
    },
    schema::enum_def::{
        ActualResponseMode, CreditAccountStatus, CreditTransactionKind, DownstreamProtocol,
        ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProfileType,
        UpstreamProtocol,
    },
    utils::ID_GENERATOR,
};

const CURSOR_VERSION: u8 = 1;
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
    pub struct RequestRecordRow {
        record_id: i64,
        pub(crate) request_id: String,
        pub(crate) client_request_id: Option<String>,
        pub(crate) api_key_id: i64,
        pub(crate) api_key_name: String,
        pub(crate) api_key_prefix: String,
        pub(crate) api_key_last4: String,
        pub(crate) client_ip: Option<String>,
        pub(crate) operation: RequestOperation,
        pub(crate) downstream_protocol: DownstreamProtocol,
        pub(crate) stream_mode: RequestStreamMode,
        pub(crate) downstream_method: String,
        pub(crate) downstream_request_url: Option<String>,
        pub(crate) downstream_request_url_truncated: Option<bool>,
        pub(crate) downstream_request_url_original_bytes: Option<i64>,
        pub(crate) requested_model_name: Option<String>,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_key: Option<String>,
        pub(crate) provider_name: Option<String>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_name: Option<String>,
        pub(crate) real_model_name: Option<String>,
        pub(crate) model_kind: Option<ModelKind>,
        pub(crate) source_id: Option<i64>,
        pub(crate) source_profile_type: Option<UpstreamProfileType>,
        pub(crate) source_base_url: Option<String>,
        pub(crate) source_base_url_truncated: Option<bool>,
        pub(crate) source_base_url_original_bytes: Option<i64>,
        pub(crate) upstream_protocol: Option<UpstreamProtocol>,
        pub(crate) source_selection_reason: Option<String>,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) provider_key_prefix: Option<String>,
        pub(crate) provider_key_last4: Option<String>,
        pub(crate) upstream_method: Option<String>,
        pub(crate) upstream_request_url: Option<String>,
        pub(crate) upstream_request_url_truncated: Option<bool>,
        pub(crate) upstream_request_url_original_bytes: Option<i64>,
        pub(crate) upstream_http_status: Option<i32>,
        pub(crate) upstream_outcome: UpstreamOutcome,
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) downstream_http_status: Option<i32>,
        pub(crate) status: RequestRecordStatus,
        pub(crate) terminal_stage: ExecutionStage,
        pub(crate) visibility: ResponseVisibility,
        pub(crate) error_code: Option<String>,
        pub(crate) error_http_status: Option<i32>,
        pub(crate) timeout_phase: Option<TimeoutPhase>,
        pub(crate) retry_after_seconds: Option<i64>,
        pub(crate) error_summary: Option<String>,
        pub(crate) error_summary_truncated: Option<bool>,
        pub(crate) error_summary_original_bytes: Option<i64>,
        pub(crate) received_at: i64,
        pub(crate) completed_at: i64,
        pub(crate) persisted_at: i64,
        pub(crate) total_duration_ms: i64,
        pub(crate) upstream_request_sent_after_ms: Option<i64>,
        pub(crate) upstream_response_headers_after_ms: Option<i64>,
        pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
        pub(crate) first_response_body_after_ms: Option<i64>,
        pub(crate) first_token_after_ms: Option<i64>,
        pub(crate) max_upstream_response_idle_ms: Option<i64>,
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
        pub(crate) operation: RequestOperation,
        pub(crate) downstream_protocol: DownstreamProtocol,
        pub(crate) stream_mode: RequestStreamMode,
        pub(crate) downstream_method: String,
        pub(crate) downstream_request_url: Option<String>,
        pub(crate) downstream_request_url_truncated: Option<bool>,
        pub(crate) downstream_request_url_original_bytes: Option<i64>,
        pub(crate) requested_model_name: Option<String>,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_key: Option<String>,
        pub(crate) provider_name: Option<String>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_name: Option<String>,
        pub(crate) real_model_name: Option<String>,
        pub(crate) model_kind: Option<ModelKind>,
        pub(crate) source_id: Option<i64>,
        pub(crate) source_profile_type: Option<UpstreamProfileType>,
        pub(crate) source_base_url: Option<String>,
        pub(crate) source_base_url_truncated: Option<bool>,
        pub(crate) source_base_url_original_bytes: Option<i64>,
        pub(crate) upstream_protocol: Option<UpstreamProtocol>,
        pub(crate) source_selection_reason: Option<String>,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) provider_key_prefix: Option<String>,
        pub(crate) provider_key_last4: Option<String>,
        pub(crate) upstream_method: Option<String>,
        pub(crate) upstream_request_url: Option<String>,
        pub(crate) upstream_request_url_truncated: Option<bool>,
        pub(crate) upstream_request_url_original_bytes: Option<i64>,
        pub(crate) upstream_http_status: Option<i32>,
        pub(crate) upstream_outcome: UpstreamOutcome,
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) downstream_http_status: Option<i32>,
        pub(crate) status: RequestRecordStatus,
        pub(crate) terminal_stage: ExecutionStage,
        pub(crate) visibility: ResponseVisibility,
        pub(crate) error_code: Option<String>,
        pub(crate) error_http_status: Option<i32>,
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

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = request_record)]
    pub struct RequestRecordListRow {
        record_id: i64,
        pub(crate) request_id: String,
        pub(crate) client_request_id: Option<String>,
        pub(crate) api_key_id: i64,
        pub(crate) api_key_name: String,
        pub(crate) api_key_prefix: String,
        pub(crate) api_key_last4: String,
        pub(crate) operation: RequestOperation,
        pub(crate) downstream_protocol: DownstreamProtocol,
        pub(crate) stream_mode: RequestStreamMode,
        pub(crate) requested_model_name: Option<String>,
        pub(crate) base_requested_model_name: Option<String>,
        pub(crate) resolved_patch_suffix: Option<String>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) provider_key: Option<String>,
        pub(crate) provider_name: Option<String>,
        pub(crate) model_id: Option<i64>,
        pub(crate) model_name: Option<String>,
        pub(crate) real_model_name: Option<String>,
        pub(crate) model_kind: Option<ModelKind>,
        pub(crate) source_id: Option<i64>,
        pub(crate) source_profile_type: Option<UpstreamProfileType>,
        pub(crate) upstream_protocol: Option<UpstreamProtocol>,
        pub(crate) source_selection_reason: Option<String>,
        pub(crate) provider_key_id: Option<i64>,
        pub(crate) provider_key_prefix: Option<String>,
        pub(crate) provider_key_last4: Option<String>,
        pub(crate) status: RequestRecordStatus,
        pub(crate) terminal_stage: ExecutionStage,
        pub(crate) visibility: ResponseVisibility,
        pub(crate) error_code: Option<String>,
        pub(crate) error_http_status: Option<i32>,
        pub(crate) upstream_http_status: Option<i32>,
        pub(crate) upstream_outcome: UpstreamOutcome,
        pub(crate) actual_response_mode: ActualResponseMode,
        pub(crate) downstream_http_status: Option<i32>,
        pub(crate) received_at: i64,
        pub(crate) completed_at: i64,
        pub(crate) total_duration_ms: i64,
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

#[derive(Debug, Clone, Default)]
pub(crate) struct RequestRecordListFilters {
    pub(crate) request_id: Option<String>,
    pub(crate) client_request_id: Option<String>,
    pub(crate) api_key_id: Option<i64>,
    pub(crate) provider_id: Option<i64>,
    pub(crate) model_id: Option<i64>,
    pub(crate) source_id: Option<i64>,
    pub(crate) provider_key_id: Option<i64>,
    pub(crate) operation: Option<RequestOperation>,
    pub(crate) status: Option<RequestRecordStatus>,
    pub(crate) stream_mode: Option<RequestStreamMode>,
    pub(crate) downstream_protocol: Option<DownstreamProtocol>,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) terminal_stage: Option<ExecutionStage>,
    pub(crate) visibility: Option<ResponseVisibility>,
    pub(crate) error_code: Option<ProxyErrorCode>,
    pub(crate) received_at_from: Option<i64>,
    pub(crate) received_at_to: Option<i64>,
    pub(crate) total_duration_ms_min: Option<i64>,
    pub(crate) total_duration_ms_max: Option<i64>,
    pub(crate) known_token_lower_bound_min: Option<i64>,
    pub(crate) known_token_lower_bound_max: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RequestRecordListQuery {
    pub(crate) filters: RequestRecordListFilters,
    pub(crate) cursor: Option<String>,
    pub(crate) limit: Option<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct RequestRecordListPage {
    pub(crate) items: Vec<RequestRecordListRow>,
    pub(crate) usage_facts: BTreeMap<i64, UsageFact>,
    pub(crate) next_cursor: Option<String>,
}

impl RequestRecordRow {
    pub(crate) const fn record_id(&self) -> i64 {
        self.record_id
    }

    pub(crate) const fn status(&self) -> RequestRecordStatus {
        self.status
    }
}

impl RequestRecordListRow {
    pub(crate) const fn record_id(&self) -> i64 {
        self.record_id
    }
}

pub(crate) struct RequestRecordRepository;

impl RequestRecordRow {
    /// Internal persistence identity used only by the writer/metrics boundary.
    pub(crate) const fn internal_record_id(&self) -> i64 {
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

pub(crate) use error::{EvidenceConflictKind, EvidencePersistenceError, PersistOutcome};
#[cfg(test)]
mod fixtures;
#[cfg(test)]
pub(crate) use fixtures::{
    models_list_record_fixture, parse_error_record_fixture, success_record_fixture,
};
#[cfg(test)]
mod tests;
