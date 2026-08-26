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
    controller::BaseError,
    credit::{CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft},
    db_object_no_default,
    schema::enum_def::{
        ActualResponseMode, CreditAccountStatus, CreditTransactionKind, DownstreamProtocol,
        ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation, RequestRecordStatus,
        RequestStreamMode, ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProfileType,
        UpstreamProtocol,
    },
    service::artifact::{
        ArtifactCaptureOutcomeV4, ArtifactKindV4, ArtifactObjectStateV4, ArtifactStorageBackendV4,
    },
    service::billing_context::BillingContextSnapshot,
    service::request_evidence::{
        EvidenceEnvelopeV11, EvidenceErrorCategory, RequestRecord as DomainRequestRecord,
        RequestRecordId, UrlSnapshot,
    },
    usage::UsageFact,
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

    pub(crate) const fn upstream_outcome(&self) -> UpstreamOutcome {
        self.upstream_outcome
    }
}

impl RequestRecordListRow {
    pub(crate) const fn record_id(&self) -> i64 {
        self.record_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeysetCursor {
    received_at: i64,
    record_id: i64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CursorPayload {
    version: u8,
    received_at: i64,
    record_id: i64,
    filters_fingerprint: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
enum CursorCodecError {
    #[error("request record cursor is not valid base64url")]
    InvalidEncoding,
    #[error("request record cursor payload is malformed")]
    InvalidPayload,
    #[error("request record cursor version is unsupported")]
    UnsupportedVersion,
    #[error("request record cursor values are out of range")]
    OutOfRange,
    #[error("request record cursor does not match the active filters")]
    FilterMismatch,
}

pub(crate) struct RequestRecordRepository;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidenceConflictKind {
    ConflictingTerminal,
    RecordWithoutReceipt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PersistOutcome {
    Inserted {
        request_record_id: i64,
        credit_account: Option<CreditAccountSnapshot>,
    },
    AlreadyPersisted {
        request_record_id: i64,
    },
    Conflict {
        existing_request_record_id: i64,
        conflict_kind: EvidenceConflictKind,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidencePersistenceError {
    Transient { category: EvidenceErrorCategory },
    Permanent { category: EvidenceErrorCategory },
}

impl EvidencePersistenceError {
    pub(crate) const fn category(self) -> EvidenceErrorCategory {
        match self {
            Self::Transient { category } | Self::Permanent { category } => category,
        }
    }

    pub(crate) const fn is_transient(self) -> bool {
        matches!(self, Self::Transient { .. })
    }

    const fn may_have_committed(self) -> bool {
        matches!(
            self,
            Self::Transient {
                category: EvidenceErrorCategory::OperationDeadline
                    | EvidenceErrorCategory::ResultChannelClosed
                    | EvidenceErrorCategory::Connection
                    | EvidenceErrorCategory::Execution
            }
        )
    }
}

impl From<PersistenceError> for EvidencePersistenceError {
    fn from(error: PersistenceError) -> Self {
        match error {
            PersistenceError::QueueFull { .. } => Self::Transient {
                category: EvidenceErrorCategory::RuntimeQueueFull,
            },
            PersistenceError::AcquireTimeout { .. } => Self::Transient {
                category: EvidenceErrorCategory::AcquireTimeout,
            },
            PersistenceError::PoolAcquire { .. } => Self::Transient {
                category: EvidenceErrorCategory::PoolAcquire,
            },
            PersistenceError::OperationDeadlineExceeded { .. } => Self::Transient {
                category: EvidenceErrorCategory::OperationDeadline,
            },
            PersistenceError::ResultChannelClosed => Self::Transient {
                category: EvidenceErrorCategory::ResultChannelClosed,
            },
            PersistenceError::Execution { .. } | PersistenceError::ReadinessUnavailable { .. } => {
                Self::Transient {
                    category: EvidenceErrorCategory::Execution,
                }
            }
            PersistenceError::ShuttingDown => Self::Permanent {
                category: EvidenceErrorCategory::Shutdown,
            },
            PersistenceError::NestedOperation => Self::Permanent {
                category: EvidenceErrorCategory::Invariant,
            },
        }
    }
}

#[derive(Debug)]
enum EvidenceTransactionError {
    Diesel(diesel::result::Error),
    Injected,
}

impl From<diesel::result::Error> for EvidenceTransactionError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Diesel(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagnosticDetailTable {
    Source,
    Acl,
    Governance,
    Usage,
    Billing,
    ProviderKey,
    PatchEvaluation,
    PatchLayer,
    PatchRule,
    PatchConflict,
    TransformSegment,
    TransformIssue,
    Truncation,
}

pub(crate) struct LoadedRequestDiagnosticRows {
    pub(crate) record_context: RequestDiagnosticRecordContext,
    pub(crate) events: Vec<request_diagnostic::RequestDiagnosticEventRow>,
    pub(crate) sources: Vec<request_diagnostic::RequestDiagnosticSourceRow>,
    pub(crate) acls: Vec<request_diagnostic::RequestDiagnosticAclRow>,
    pub(crate) governance: Vec<request_diagnostic::RequestDiagnosticGovernanceRow>,
    pub(crate) usage: Vec<request_diagnostic::RequestDiagnosticUsageRow>,
    pub(crate) billing: Vec<request_diagnostic::RequestDiagnosticBillingRow>,
    pub(crate) provider_keys: Vec<request_diagnostic::RequestDiagnosticProviderKeyRow>,
    pub(crate) patch_evaluations: Vec<request_diagnostic::RequestDiagnosticPatchEvaluationRow>,
    pub(crate) patch_layers: Vec<request_diagnostic::RequestDiagnosticPatchLayerRow>,
    pub(crate) patch_rules: Vec<request_diagnostic::RequestDiagnosticPatchRuleRow>,
    pub(crate) patch_conflicts: Vec<request_diagnostic::RequestDiagnosticPatchConflictRow>,
    pub(crate) transform_segments: Vec<request_diagnostic::RequestDiagnosticTransformSegmentRow>,
    pub(crate) transform_issues: Vec<request_diagnostic::RequestDiagnosticTransformIssueRow>,
    pub(crate) truncations: Vec<request_diagnostic::RequestDiagnosticTruncationRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PersistEnvelopeFailpoint {
    None,
    BeforeTransactionTransient,
    AfterRequestRecordInsert,
    AfterUsageFactInsert,
    AfterInitialCostFactInsert,
    AfterInitialCostFactLineInsert,
    AfterInitialCostFactIssueInsert,
    AfterCreditTransactionInsert,
    AfterCreditSettlementInsert,
    AfterCreditProjectionUpdate,
    AfterReportedCostEvidenceInsert,
    AfterApiKeyRollupInsert,
    AfterDiagnosticEventInsert,
    AfterDiagnosticDetailInsert(DiagnosticDetailTable),
    AfterArtifactInsert,
    AfterReceiptInsert,
    AfterCommitAmbiguous,
}

impl RequestRecordRow {
    /// Internal persistence identity used only by the writer/metrics boundary.
    pub(crate) const fn internal_record_id(&self) -> i64 {
        self.record_id
    }
}

impl RequestRecordRepository {
    pub(crate) async fn persist_envelope(
        database: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV11,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        Self::persist_envelope_inner(database, envelope, PersistEnvelopeFailpoint::None).await
    }

    #[cfg(test)]
    async fn persist_envelope_with_failpoint(
        database: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV11,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        Self::persist_envelope_inner(database, envelope, failpoint).await
    }

    async fn persist_envelope_inner(
        database: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV11,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        if failpoint == PersistEnvelopeFailpoint::BeforeTransactionTransient {
            return Err(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Execution,
            });
        }
        let new_record =
            NewRequestRecordRow::try_from(envelope.request_record()).map_err(|_| {
                EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Validation,
                }
            })?;
        let mapped_diagnostic_events = envelope
            .diagnostic_events()
            .iter()
            .map(|event| MappedRequestDiagnosticEvent::try_from_domain(event, 1))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Validation,
            })?;
        let diagnostic_event_count =
            i32::try_from(mapped_diagnostic_events.len()).map_err(|_| {
                EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Invariant,
                }
            })?;
        let artifact_initial_manifests = envelope.artifact_initial_manifests().to_vec();
        let artifact_count = i32::try_from(artifact_initial_manifests.len()).map_err(|_| {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }
        })?;
        let usage_fact = envelope.usage_fact().cloned();
        let usage_totals = usage_fact
            .as_ref()
            .map(|fact| fact.derived_totals())
            .transpose()
            .map_err(|_| EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Validation,
            })?;
        let usage_fact_present = usage_fact.is_some();
        let initial_cost_fact = envelope.initial_cost_fact().cloned();
        let cost_fact_present = initial_cost_fact.is_some();
        let billing_context = envelope.billing_context().cloned();
        let credit_settlement = envelope.credit_settlement().cloned();
        let credit_transaction = envelope.credit_transaction().copied();
        let credit_balance_projection = envelope.credit_balance_projection().copied();
        let credit_settlement_present = credit_settlement.is_some();
        let credit_transaction_count = i32::from(credit_transaction.is_some());
        let reported_cost_evidence = envelope.reported_cost_evidence().cloned();
        let initial_cost_fact_id = initial_cost_fact
            .as_ref()
            .map(|_| ID_GENERATOR.generate_id());
        let request_id = envelope.request_id().as_str().to_string();
        let schema_version = i32::try_from(envelope.schema_version()).map_err(|_| {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }
        })?;
        let content_sha256 = envelope.content_sha256().to_string();
        let backend = database.backend();

        let attempt_request_id = request_id.clone();
        let attempt_content_sha256 = content_sha256.clone();
        let attempt_diagnostic_events = mapped_diagnostic_events;
        let attempt_artifact_initial_manifests = artifact_initial_manifests;
        let attempt_usage_fact = usage_fact;
        let attempt_initial_cost_fact = initial_cost_fact;
        let attempt_billing_context = billing_context;
        let attempt_credit_settlement = credit_settlement;
        let attempt_credit_transaction = credit_transaction;
        let attempt_credit_balance_projection = credit_balance_projection;
        let attempt_reported_cost_evidence = reported_cost_evidence;
        let attempt_known_token_lower_bound =
            usage_totals.map_or(0, |totals| totals.known_token_lower_bound);
        let attempt_token_usage_gap_count =
            i64::from(usage_totals.is_some_and(|totals| totals.token_usage_gap));
        let result = database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(envelope_postgres_model, envelope_sqlite_model),
                        insert_rows(insert_diagnostic_rows),
                        {
                        use diesel::OptionalExtension;
                        use diesel_async::AsyncConnection;

                        let lookup_request_id = attempt_request_id.clone();
                        let lookup_content_sha256 = attempt_content_sha256.clone();
                        let transaction_result: Result<
                            PersistOutcome,
                            EvidenceTransactionError,
                        > = conn
                            .transaction(async move |conn| {
                                let query = request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&attempt_request_id),
                                    )
                                    .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                let existing_receipt =
                                    diesel_async::RunQueryDsl::first::<
                                        RequestEvidenceEnvelopeReceiptRowDb,
                                    >(query, &mut *conn)
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db());
                                if let Some(receipt) = existing_receipt {
                                    return Ok(outcome_for_receipt(
                                        &receipt,
                                        schema_version,
                                        &attempt_content_sha256,
                                        diagnostic_event_count,
                                        artifact_count,
                                        usage_fact_present,
                                        cost_fact_present,
                                        credit_settlement_present,
                                        credit_transaction_count,
                                    ));
                                }

                                let query = request_record::table
                                    .filter(
                                        request_record::dsl::request_id
                                            .eq(&attempt_request_id),
                                    )
                                    .select(request_record::dsl::record_id);
                                let existing_record_id =
                                    diesel_async::RunQueryDsl::first::<i64>(query, &mut *conn)
                                        .await
                                        .optional()?;
                                if let Some(existing_request_record_id) = existing_record_id {
                                    // Under PostgreSQL READ COMMITTED, a receipt can become visible
                                    // between the first receipt query and this Record query. Check
                                    // once more before classifying an actual concurrent winner as
                                    // a Record-without-receipt conflict.
                                    let query = request_evidence_envelope_receipt::table
                                        .filter(
                                            request_evidence_envelope_receipt::dsl::request_id
                                                .eq(&attempt_request_id),
                                        )
                                        .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                    let committed_receipt =
                                        diesel_async::RunQueryDsl::first::<
                                            RequestEvidenceEnvelopeReceiptRowDb,
                                        >(query, &mut *conn)
                                        .await
                                        .optional()?
                                        .map(|row| row.from_db());
                                    if let Some(receipt) = committed_receipt {
                                        return Ok(outcome_for_receipt(
                                            &receipt,
                                            schema_version,
                                            &attempt_content_sha256,
                                            diagnostic_event_count,
                                            artifact_count,
                                            usage_fact_present,
                                            cost_fact_present,
                                            credit_settlement_present,
                                            credit_transaction_count,
                                        ));
                                    }
                                    return Ok(PersistOutcome::Conflict {
                                        existing_request_record_id,
                                        conflict_kind:
                                            EvidenceConflictKind::RecordWithoutReceipt,
                                    });
                                }

                                let mut locked_credit = if let Some(settlement) =
                                    attempt_credit_settlement.as_ref()
                                {
                                    let context = attempt_billing_context
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let projection_draft = attempt_credit_balance_projection
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    match backend {
                                        DatabaseBackendKind::Postgres => {
                                            let lock_key = CREDIT_ACCOUNT_LOCK_NAMESPACE
                                                ^ settlement.credit_account_id.rotate_left(17);
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::sql_query(format!(
                                                    "SELECT pg_advisory_xact_lock({lock_key})"
                                                )),
                                                &mut *conn,
                                            )
                                            .await?;
                                            let locked = diesel_async::RunQueryDsl::get_result::<
                                                CreditAccountLockRow,
                                            >(
                                                diesel::sql_query(format!(
                                                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                                                    settlement.credit_account_id
                                                )),
                                                &mut *conn,
                                            )
                                            .await
                                            .optional()?;
                                            if locked.as_ref().map(|row| row.id)
                                                != Some(settlement.credit_account_id)
                                            {
                                                return Err(EvidenceTransactionError::Injected);
                                            }
                                        }
                                        DatabaseBackendKind::Sqlite => {
                                            diesel_async::RunQueryDsl::execute(
                                                diesel::update(
                                                    credit_account::table.filter(
                                                        credit_account::dsl::id.eq(i64::MIN),
                                                    ),
                                                )
                                                .set(
                                                    credit_account::dsl::updated_at
                                                        .eq(credit_account::dsl::updated_at),
                                                ),
                                                &mut *conn,
                                            )
                                            .await?;
                                        }
                                    }
                                    let account = diesel_async::RunQueryDsl::first::<
                                        CreditAccountRowDb,
                                    >(
                                        credit_account::table
                                            .filter(
                                                credit_account::dsl::id
                                                    .eq(settlement.credit_account_id),
                                            )
                                            .select(CreditAccountRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let projection = diesel_async::RunQueryDsl::first::<
                                        CreditBalanceProjectionRowDb,
                                    >(
                                        credit_balance_projection::table
                                            .filter(
                                                credit_balance_projection::dsl::credit_account_id
                                                    .eq(settlement.credit_account_id),
                                            )
                                            .select(CreditBalanceProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let fx_fact = diesel_async::RunQueryDsl::first::<FxRateFactRowDb>(
                                        fx_rate_fact::table
                                            .filter(
                                                fx_rate_fact::dsl::id.eq(settlement.fx_rate_fact_id),
                                            )
                                            .select(FxRateFactRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    let fx_observation = diesel_async::RunQueryDsl::first::<
                                        FxRateObservationRowDb,
                                    >(
                                        fx_rate_observation::table
                                            .filter(
                                                fx_rate_observation::dsl::id
                                                    .eq(fx_fact.observation_id),
                                            )
                                            .select(FxRateObservationRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .map(|row| row.from_db())
                                    .ok_or(EvidenceTransactionError::Injected)?;
                                    validate_credit_persistence_basis(
                                        new_record.api_key_id,
                                        context,
                                        settlement,
                                        attempt_credit_transaction.as_ref(),
                                        projection_draft,
                                        &account,
                                        &projection,
                                        &fx_fact,
                                        &fx_observation,
                                    )?;
                                    Some((account, projection))
                                } else {
                                    if attempt_credit_transaction.is_some()
                                        || attempt_credit_balance_projection.is_some()
                                    {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    None
                                };

                                let query = diesel::insert_into(request_record::table)
                                    .values(NewRequestRecordRowDb::to_db(&new_record))
                                    .returning(RequestRecordRowDb::as_returning());
                                let inserted = diesel_async::RunQueryDsl::get_result::<
                                    RequestRecordRowDb,
                                >(query, &mut *conn)
                                .await?
                                .from_db();
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterRequestRecordInsert,
                                )?;

                                if let Some(fact) = attempt_usage_fact.as_ref() {
                                    let usage_fact_row =
                                        encode_usage_fact_row(inserted.record_id, fact)
                                            .map_err(|_| EvidenceTransactionError::Injected)?;
                                    let query = diesel::insert_into(usage_fact::table)
                                        .values(UsageFactRowDb::to_db(&usage_fact_row));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterUsageFactInsert,
                                    )?;
                                }

                                if let Some(fact) = attempt_initial_cost_fact.as_ref() {
                                    let cost_fact_id = initial_cost_fact_id
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let (parent, lines, issues) = encode_cost_fact_aggregate(
                                        cost_fact_id,
                                        inserted.record_id,
                                        inserted.persisted_at,
                                        fact,
                                    )
                                    .map_err(|_| EvidenceTransactionError::Injected)?;
                                    let query = diesel::insert_into(cost_fact::table)
                                        .values(CostFactRowDb::to_db(&parent));
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        query,
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
                                    )?;

                                    for line in &lines {
                                        let query = diesel::insert_into(cost_fact_line::table)
                                            .values(CostFactLineRowDb::to_db(line));
                                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                            .await?;
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
                                        )?;
                                    }
                                    for issue in &issues {
                                        let query = diesel::insert_into(cost_fact_issue::table)
                                            .values(CostFactIssueRowDb::to_db(issue));
                                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                            .await?;
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
                                        )?;
                                    }
                                }

                                let mut committed_credit_account = None;
                                if let Some(settlement) = attempt_credit_settlement.as_ref() {
                                    let (account, mut projection) = locked_credit
                                        .take()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    let transaction = attempt_credit_transaction.map(|draft| {
                                        CreditTransactionRow {
                                            id: ID_GENERATOR.generate_id(),
                                            credit_account_id: settlement.credit_account_id,
                                            kind: draft.kind,
                                            amount_picos: draft.amount_picos,
                                            operation_id: None,
                                            reason: None,
                                            request_record_id: Some(inserted.record_id),
                                            replenishment_cycle_id: None,
                                            created_at: inserted.persisted_at,
                                        }
                                    });
                                    if let Some(transaction) = transaction.as_ref() {
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::insert_into(credit_transaction::table).values(
                                                CreditTransactionRowDb::to_db(transaction),
                                            ),
                                            &mut *conn,
                                        )
                                        .await?;
                                        if affected != 1 {
                                            return Err(EvidenceTransactionError::Injected);
                                        }
                                        fail_if(
                                            failpoint,
                                            PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
                                        )?;
                                    }

                                    let settlement_row = CreditSettlementRow {
                                        id: ID_GENERATOR.generate_id(),
                                        request_record_id: inserted.record_id,
                                        cost_fact_id: initial_cost_fact_id
                                            .ok_or(EvidenceTransactionError::Injected)?,
                                        credit_account_id: settlement.credit_account_id,
                                        fx_rate_fact_id: settlement.fx_rate_fact_id,
                                        status: settlement.status,
                                        source_currency: settlement
                                            .source_currency
                                            .as_ref()
                                            .map(|currency| currency.as_str().to_string()),
                                        source_amount_picos: settlement.source_amount_picos,
                                        account_currency: settlement.account_currency,
                                        converted_amount_picos: settlement.converted_amount_picos,
                                        credit_transaction_id: transaction
                                            .as_ref()
                                            .map(|transaction| transaction.id),
                                        unknown_exposure_delta: i64::try_from(
                                            settlement.unknown_exposure_delta,
                                        )
                                        .map_err(|_| EvidenceTransactionError::Injected)?,
                                        failure_reason: settlement
                                            .failure_reason
                                            .map(|reason| reason.as_str().to_string()),
                                        created_at: inserted.persisted_at,
                                    };
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::insert_into(credit_settlement::table)
                                            .values(CreditSettlementRowDb::to_db(&settlement_row)),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
                                    )?;

                                    let mutation = attempt_credit_balance_projection
                                        .as_ref()
                                        .ok_or(EvidenceTransactionError::Injected)?;
                                    apply_credit_projection_mutation(
                                        &mut projection,
                                        mutation,
                                        transaction.as_ref().map(|transaction| transaction.id),
                                        inserted.persisted_at,
                                    )?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::update(credit_balance_projection::table.filter(
                                            credit_balance_projection::dsl::credit_account_id
                                                .eq(projection.credit_account_id),
                                        ))
                                        .set((
                                            credit_balance_projection::dsl::revision
                                                .eq(projection.revision),
                                            credit_balance_projection::dsl::available_amount_picos
                                                .eq(projection.available_amount_picos),
                                            credit_balance_projection::dsl::consumed_amount_picos
                                                .eq(projection.consumed_amount_picos),
                                            credit_balance_projection::dsl::unknown_exposure_count
                                                .eq(projection.unknown_exposure_count),
                                            credit_balance_projection::dsl::last_transaction_id
                                                .eq(projection.last_transaction_id),
                                            credit_balance_projection::dsl::updated_at
                                                .eq(projection.updated_at),
                                        )),
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
                                    )?;
                                    committed_credit_account = Some(credit_account_snapshot(
                                        account,
                                        projection,
                                    )?);
                                }

                                if let Some(evidence) = attempt_reported_cost_evidence.as_ref() {
                                    let row = encode_reported_cost_evidence_row(
                                        inserted.record_id,
                                        evidence,
                                    );
                                    let query = diesel::insert_into(reported_cost_evidence::table)
                                        .values(ReportedCostEvidenceRowDb::to_db(&row));
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        query,
                                        &mut *conn,
                                    )
                                    .await?;
                                    if affected != 1 {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    fail_if(
                                        failpoint,
                                        PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
                                    )?;
                                }

                                let api_key_exists =
                                    diesel_async::RunQueryDsl::first::<i64>(
                                        api_key::table
                                            .filter(api_key::dsl::id.eq(inserted.api_key_id))
                                            .select(api_key::dsl::id),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()?
                                    .is_some();
                                if api_key_exists {
                                    let settled_at = inserted.persisted_at;
                                    let daily_rollup = NewApiKeyRollupDaily {
                                        api_key_id: inserted.api_key_id,
                                        day_bucket: day_bucket_start(inserted.completed_at),
                                        request_count: 1,
                                        known_token_lower_bound: attempt_known_token_lower_bound,
                                        token_usage_gap_count: attempt_token_usage_gap_count,
                                        last_request_at: Some(inserted.completed_at),
                                        created_at: settled_at,
                                        updated_at: settled_at,
                                    };
                                    let query = diesel::insert_into(api_key_rollup_daily::table)
                                        .values(NewApiKeyRollupDailyDb::to_db(&daily_rollup))
                                        .on_conflict((
                                            api_key_rollup_daily::dsl::api_key_id,
                                            api_key_rollup_daily::dsl::day_bucket,
                                        ))
                                        .do_update()
                                        .set((
                                            api_key_rollup_daily::dsl::request_count.eq(
                                                api_key_rollup_daily::dsl::request_count
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::request_count,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::known_token_lower_bound.eq(
                                                api_key_rollup_daily::dsl::known_token_lower_bound
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::known_token_lower_bound,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::token_usage_gap_count.eq(
                                                api_key_rollup_daily::dsl::token_usage_gap_count
                                                    + excluded(
                                                        api_key_rollup_daily::dsl::token_usage_gap_count,
                                                    ),
                                            ),
                                            api_key_rollup_daily::dsl::last_request_at.eq(excluded(
                                                api_key_rollup_daily::dsl::last_request_at,
                                            )),
                                            api_key_rollup_daily::dsl::updated_at.eq(excluded(
                                                api_key_rollup_daily::dsl::updated_at,
                                            )),
                                        ));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;

                                    let monthly_rollup = NewApiKeyRollupMonthly {
                                        api_key_id: inserted.api_key_id,
                                        month_bucket: month_bucket_start(inserted.completed_at),
                                        request_count: 1,
                                        known_token_lower_bound: attempt_known_token_lower_bound,
                                        token_usage_gap_count: attempt_token_usage_gap_count,
                                        last_request_at: Some(inserted.completed_at),
                                        created_at: settled_at,
                                        updated_at: settled_at,
                                    };
                                    let query = diesel::insert_into(api_key_rollup_monthly::table)
                                        .values(NewApiKeyRollupMonthlyDb::to_db(&monthly_rollup))
                                        .on_conflict((
                                            api_key_rollup_monthly::dsl::api_key_id,
                                            api_key_rollup_monthly::dsl::month_bucket,
                                        ))
                                        .do_update()
                                        .set((
                                            api_key_rollup_monthly::dsl::request_count.eq(
                                                api_key_rollup_monthly::dsl::request_count
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::request_count,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::known_token_lower_bound.eq(
                                                api_key_rollup_monthly::dsl::known_token_lower_bound
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::known_token_lower_bound,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::token_usage_gap_count.eq(
                                                api_key_rollup_monthly::dsl::token_usage_gap_count
                                                    + excluded(
                                                        api_key_rollup_monthly::dsl::token_usage_gap_count,
                                                    ),
                                            ),
                                            api_key_rollup_monthly::dsl::last_request_at.eq(
                                                excluded(
                                                    api_key_rollup_monthly::dsl::last_request_at,
                                                ),
                                            ),
                                            api_key_rollup_monthly::dsl::updated_at.eq(excluded(
                                                api_key_rollup_monthly::dsl::updated_at,
                                            )),
                                        ));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterApiKeyRollupInsert,
                                )?;

                                let mut mapped_diagnostic_events = attempt_diagnostic_events;
                                for mapped in &mut mapped_diagnostic_events {
                                    mapped.set_request_record_id(inserted.record_id);
                                }
                                let new_event_rows = mapped_diagnostic_events
                                    .iter()
                                    .map(|mapped| {
                                        NewRequestDiagnosticEventRowDb::to_db(&mapped.event)
                                    })
                                    .collect::<Vec<_>>();
                                if !new_event_rows.is_empty() {
                                    let inserted_count = insert_diagnostic_rows!(
                                        &mut *conn,
                                        request_diagnostic_event::table,
                                        &new_event_rows
                                    );
                                    if inserted_count != new_event_rows.len() {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                }
                                let query = request_diagnostic_event::table
                                    .filter(
                                        request_diagnostic_event::dsl::request_record_id
                                            .eq(inserted.record_id),
                                    )
                                    .order(request_diagnostic_event::dsl::sequence.asc())
                                    .select(RequestDiagnosticEventRowDb::as_select());
                                let inserted_event_rows =
                                    diesel_async::RunQueryDsl::load::<
                                        RequestDiagnosticEventRowDb,
                                    >(query, &mut *conn)
                                    .await?
                                    .into_iter()
                                    .map(RequestDiagnosticEventRowDb::from_db)
                                    .collect::<Vec<_>>();
                                if inserted_event_rows.len() != mapped_diagnostic_events.len() {
                                    return Err(EvidenceTransactionError::Injected);
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterDiagnosticEventInsert,
                                )?;

                                let mut source_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticSourceRow,
                                > = Vec::new();
                                let mut acl_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticAclRow,
                                > = Vec::new();
                                let mut governance_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticGovernanceRow,
                                > = Vec::new();
                                let mut usage_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticUsageRow,
                                > = Vec::new();
                                let mut billing_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticBillingRow,
                                > = Vec::new();
                                let mut provider_key_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticProviderKeyRow,
                                > = Vec::new();
                                let mut patch_evaluation_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchEvaluationRow,
                                > = Vec::new();
                                let mut patch_layer_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchLayerRow,
                                > = Vec::new();
                                let mut patch_rule_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchRuleRow,
                                > = Vec::new();
                                let mut patch_conflict_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticPatchConflictRow,
                                > = Vec::new();
                                let mut transform_segment_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTransformSegmentRow,
                                > = Vec::new();
                                let mut transform_issue_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTransformIssueRow,
                                > = Vec::new();
                                let mut truncation_rows: Vec<
                                    request_diagnostic::NewRequestDiagnosticTruncationRow,
                                > = Vec::new();

                                for (mut mapped, inserted_event) in mapped_diagnostic_events
                                    .into_iter()
                                    .zip(inserted_event_rows)
                                {
                                    if i32::from(mapped.event.sequence)
                                        != inserted_event.sequence
                                        || mapped.event.request_id != inserted_event.request_id
                                        || mapped.event.request_record_id
                                            != inserted_event.request_record_id
                                    {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                    mapped.detail.set_event_id(inserted_event.event_id);
                                    match mapped.detail {
                                        MappedRequestDiagnosticDetail::Source(row) => {
                                            source_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Acl(row) => acl_rows.push(row),
                                        MappedRequestDiagnosticDetail::Governance(row) => {
                                            governance_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Usage(row) => {
                                            usage_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Billing(row) => {
                                            billing_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::ProviderKey(row) => {
                                            provider_key_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchEvaluation(row) => {
                                            patch_evaluation_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchLayer(row) => {
                                            patch_layer_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchRule(row) => {
                                            patch_rule_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::PatchConflict(row) => {
                                            patch_conflict_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::TransformSegment(row) => {
                                            transform_segment_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::TransformIssue(row) => {
                                            transform_issue_rows.push(row)
                                        }
                                        MappedRequestDiagnosticDetail::Truncation(row) => {
                                            truncation_rows.push(row)
                                        }
                                    }
                                }

                                macro_rules! insert_detail_rows {
                                    ($counter:ident, $rows:ident, $table:ident, $db_row:ident, $kind:ident) => {
                                        if !$rows.is_empty() {
                                            let db_rows = $rows
                                                .iter()
                                                .map($db_row::to_db)
                                                .collect::<Vec<_>>();
                                            $counter = $counter
                                                .checked_add(
                                                    insert_diagnostic_rows!(
                                                        &mut *conn,
                                                        $table::table,
                                                        &db_rows
                                                    ),
                                                )
                                                .ok_or(EvidenceTransactionError::Injected)?;
                                            fail_if(
                                                failpoint,
                                                PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                                                    DiagnosticDetailTable::$kind,
                                                ),
                                            )?;
                                        }
                                    };
                                }

                                let mut detail_rows_inserted = 0_usize;
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    source_rows,
                                    request_diagnostic_source,
                                    NewRequestDiagnosticSourceRowDb,
                                    Source
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    acl_rows,
                                    request_diagnostic_acl,
                                    NewRequestDiagnosticAclRowDb,
                                    Acl
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    governance_rows,
                                    request_diagnostic_governance,
                                    NewRequestDiagnosticGovernanceRowDb,
                                    Governance
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    usage_rows,
                                    request_diagnostic_usage,
                                    NewRequestDiagnosticUsageRowDb,
                                    Usage
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    billing_rows,
                                    request_diagnostic_billing,
                                    NewRequestDiagnosticBillingRowDb,
                                    Billing
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    provider_key_rows,
                                    request_diagnostic_provider_key,
                                    NewRequestDiagnosticProviderKeyRowDb,
                                    ProviderKey
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_evaluation_rows,
                                    request_diagnostic_patch_evaluation,
                                    NewRequestDiagnosticPatchEvaluationRowDb,
                                    PatchEvaluation
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_layer_rows,
                                    request_diagnostic_patch_layer,
                                    NewRequestDiagnosticPatchLayerRowDb,
                                    PatchLayer
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_rule_rows,
                                    request_diagnostic_patch_rule,
                                    NewRequestDiagnosticPatchRuleRowDb,
                                    PatchRule
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    patch_conflict_rows,
                                    request_diagnostic_patch_conflict,
                                    NewRequestDiagnosticPatchConflictRowDb,
                                    PatchConflict
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    transform_segment_rows,
                                    request_diagnostic_transform_segment,
                                    NewRequestDiagnosticTransformSegmentRowDb,
                                    TransformSegment
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    transform_issue_rows,
                                    request_diagnostic_transform_issue,
                                    NewRequestDiagnosticTransformIssueRowDb,
                                    TransformIssue
                                );
                                insert_detail_rows!(
                                    detail_rows_inserted,
                                    truncation_rows,
                                    request_diagnostic_truncation,
                                    NewRequestDiagnosticTruncationRowDb,
                                    Truncation
                                );
                                if detail_rows_inserted
                                    != usize::try_from(diagnostic_event_count)
                                        .map_err(|_| EvidenceTransactionError::Injected)?
                                {
                                    return Err(EvidenceTransactionError::Injected);
                                }

                                let artifact_rows = attempt_artifact_initial_manifests
                                    .iter()
                                    .map(|manifest| {
                                        NewRequestArtifactRow::try_from_manifest(
                                            inserted.record_id,
                                            manifest,
                                        )
                                        .map_err(|_| EvidenceTransactionError::Injected)
                                    })
                                    .collect::<Result<Vec<_>, _>>()?;
                                if !artifact_rows.is_empty() {
                                    let db_rows = artifact_rows
                                        .iter()
                                        .map(NewRequestArtifactRowDb::to_db)
                                        .collect::<Vec<_>>();
                                    let inserted_count = insert_diagnostic_rows!(
                                        &mut *conn,
                                        request_artifact::table,
                                        &db_rows
                                    );
                                    if inserted_count != artifact_rows.len() {
                                        return Err(EvidenceTransactionError::Injected);
                                    }
                                }
                                fail_if(failpoint, PersistEnvelopeFailpoint::AfterArtifactInsert)?;

                                let receipt = NewRequestEvidenceEnvelopeReceiptRow {
                                    request_id: attempt_request_id,
                                    request_record_id: inserted.record_id,
                                    schema_version,
                                    content_sha256: attempt_content_sha256,
                                    diagnostic_event_count,
                                    artifact_count,
                                    usage_fact_present,
                                    cost_fact_present,
                                    credit_settlement_present,
                                    credit_transaction_count,
                                    persisted_at: inserted.persisted_at,
                                };
                                let query =
                                    diesel::insert_into(request_evidence_envelope_receipt::table)
                                        .values(NewRequestEvidenceEnvelopeReceiptRowDb::to_db(
                                            &receipt,
                                        ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterReceiptInsert,
                                )?;

                                Ok(PersistOutcome::Inserted {
                                    request_record_id: inserted.record_id,
                                    credit_account: committed_credit_account,
                                })
                            })
                            .await;

                        let outcome = match transaction_result {
                            Ok(outcome) => outcome,
                            Err(error) if is_unique_violation(&error) => {
                                let query = request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&lookup_request_id),
                                    )
                                    .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                let receipt = diesel_async::RunQueryDsl::first::<
                                    RequestEvidenceEnvelopeReceiptRowDb,
                                >(query, &mut **conn)
                                .await
                                .optional()
                                .map_err(|error| classify_diesel_error(error, backend))?
                                .map(|row| row.from_db());
                                if let Some(receipt) = receipt {
                                    outcome_for_receipt(
                                        &receipt,
                                        schema_version,
                                        &lookup_content_sha256,
                                        diagnostic_event_count,
                                        artifact_count,
                                        usage_fact_present,
                                        cost_fact_present,
                                        credit_settlement_present,
                                        credit_transaction_count,
                                    )
                                } else {
                                    let query = request_record::table
                                        .filter(
                                            request_record::dsl::request_id
                                                .eq(&lookup_request_id),
                                        )
                                        .select(request_record::dsl::record_id);
                                    match diesel_async::RunQueryDsl::first::<i64>(
                                        query,
                                        &mut **conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|error| classify_diesel_error(error, backend))?
                                    {
                                        Some(existing_request_record_id) => {
                                            let query = request_evidence_envelope_receipt::table
                                                .filter(
                                                    request_evidence_envelope_receipt::dsl::request_id
                                                        .eq(&lookup_request_id),
                                                )
                                                .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                                            let committed_receipt = diesel_async::RunQueryDsl::first::<
                                                RequestEvidenceEnvelopeReceiptRowDb,
                                            >(query, &mut **conn)
                                            .await
                                            .optional()
                                            .map_err(|error| classify_diesel_error(error, backend))?
                                            .map(|row| row.from_db());
                                            if let Some(receipt) = committed_receipt {
                                                outcome_for_receipt(
                                                    &receipt,
                                                    schema_version,
                                                    &lookup_content_sha256,
                                                    diagnostic_event_count,
                                                    artifact_count,
                                                    usage_fact_present,
                                                    cost_fact_present,
                                                    credit_settlement_present,
                                                    credit_transaction_count,
                                                )
                                            } else {
                                                PersistOutcome::Conflict {
                                                    existing_request_record_id,
                                                    conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
                                                }
                                            }
                                        }
                                        None => {
                                            return Err(EvidencePersistenceError::Permanent {
                                                category: EvidenceErrorCategory::Constraint,
                                            });
                                        }
                                    }
                                }
                            }
                            Err(error) => return Err(classify_transaction_error(error, backend)),
                        };

                        if failpoint == PersistEnvelopeFailpoint::AfterCommitAmbiguous {
                            return Err(EvidencePersistenceError::Transient {
                                category: EvidenceErrorCategory::OperationDeadline,
                            });
                        }
                        Ok(outcome)
                        }
                    )
                })
            })
            .await;

        match result {
            Ok(outcome) => Ok(outcome),
            Err(error) if error.may_have_committed() => {
                match Self::resolve_existing_envelope(
                    database,
                    &request_id,
                    schema_version,
                    &content_sha256,
                    diagnostic_event_count,
                    artifact_count,
                    usage_fact_present,
                    cost_fact_present,
                    credit_settlement_present,
                    credit_transaction_count,
                )
                .await
                {
                    Ok(Some(outcome)) => Ok(outcome),
                    Ok(None) | Err(_) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    async fn resolve_existing_envelope(
        database: &DatabaseRuntime,
        request_id: &str,
        schema_version: i32,
        content_sha256: &str,
        diagnostic_event_count: i32,
        artifact_count: i32,
        usage_fact_present: bool,
        cost_fact_present: bool,
        credit_settlement_present: bool,
        credit_transaction_count: i32,
    ) -> Result<Option<PersistOutcome>, EvidencePersistenceError> {
        let request_id = request_id.to_string();
        let content_sha256 = content_sha256.to_string();
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel::OptionalExtension;

                        let query = request_evidence_envelope_receipt::table
                            .filter(
                                request_evidence_envelope_receipt::dsl::request_id.eq(&request_id),
                            )
                            .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                        let receipt = diesel_async::RunQueryDsl::first::<
                            RequestEvidenceEnvelopeReceiptRowDb,
                        >(query, &mut **conn)
                        .await
                        .optional()
                        .map_err(|error| classify_diesel_error(error, backend))?
                        .map(|row| row.from_db());
                        if let Some(receipt) = receipt {
                            return Ok(Some(outcome_for_receipt(
                                &receipt,
                                schema_version,
                                &content_sha256,
                                diagnostic_event_count,
                                artifact_count,
                                usage_fact_present,
                                cost_fact_present,
                                credit_settlement_present,
                                credit_transaction_count,
                            )));
                        }

                        let query = request_record::table
                            .filter(request_record::dsl::request_id.eq(&request_id))
                            .select(request_record::dsl::record_id);
                        let existing_record_id =
                            diesel_async::RunQueryDsl::first::<i64>(query, &mut **conn)
                                .await
                                .optional()
                                .map_err(|error| classify_diesel_error(error, backend))?;
                        let Some(existing_request_record_id) = existing_record_id else {
                            return Ok(None);
                        };

                        let query = request_evidence_envelope_receipt::table
                            .filter(
                                request_evidence_envelope_receipt::dsl::request_id.eq(&request_id),
                            )
                            .select(RequestEvidenceEnvelopeReceiptRowDb::as_select());
                        let committed_receipt = diesel_async::RunQueryDsl::first::<
                            RequestEvidenceEnvelopeReceiptRowDb,
                        >(query, &mut **conn)
                        .await
                        .optional()
                        .map_err(|error| classify_diesel_error(error, backend))?
                        .map(|row| row.from_db());
                        Ok(Some(match committed_receipt {
                            Some(receipt) => outcome_for_receipt(
                                &receipt,
                                schema_version,
                                &content_sha256,
                                diagnostic_event_count,
                                artifact_count,
                                usage_fact_present,
                                cost_fact_present,
                                credit_settlement_present,
                                credit_transaction_count,
                            ),
                            None => PersistOutcome::Conflict {
                                existing_request_record_id,
                                conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
                            },
                        }))
                    })
                })
            })
            .await
    }

    #[cfg(test)]
    pub(crate) async fn insert(
        database: &DatabaseRuntime,
        record: &DomainRequestRecord,
    ) -> DbResult<RequestRecordRow> {
        let envelope = EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            Vec::new(),
        )
        .map_err(|error| BaseError::InternalServerError(Some(error.to_string())))?;
        let request_record_id = match Self::persist_envelope(database, &envelope).await {
            Ok(PersistOutcome::Inserted {
                request_record_id, ..
            }) => request_record_id,
            Ok(PersistOutcome::AlreadyPersisted { .. } | PersistOutcome::Conflict { .. }) => {
                return Err(BaseError::DatabaseDup(Some(
                    "request_id already has an immutable RequestRecord".to_string(),
                )));
            }
            Err(error) => {
                return Err(BaseError::DatabaseFatal(Some(format!(
                    "evidence persistence failed ({})",
                    error.category().as_str()
                ))));
            }
        };
        Self::get_by_record_id_for_metrics(database, request_record_id).await
    }

    #[cfg(test)]
    pub(crate) async fn insert_record_without_receipt_for_test(
        database: &DatabaseRuntime,
        record: &DomainRequestRecord,
    ) -> DbResult<RequestRecordRow> {
        let new_record = NewRequestRecordRow::try_from(record)?;
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let query = diesel::insert_into(request_record::table)
                                .values(NewRequestRecordRowDb::to_db(&new_record))
                                .returning(RequestRecordRowDb::as_returning());
                            let inserted = diesel_async::RunQueryDsl::get_result::<
                                RequestRecordRowDb,
                            >(query, &mut *conn)
                            .await
                            .map_err(map_insert_error)?
                            .from_db();

                            Ok(inserted)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub(crate) async fn get_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestRecordRow> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = request_record::table
                            .filter(request_record::dsl::request_id.eq(&request_id))
                            .select(RequestRecordRowDb::as_select());
                        diesel_async::RunQueryDsl::first::<RequestRecordRowDb>(query, &mut **conn)
                            .await
                            .map(|row| row.from_db())
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => BaseError::NotFound(Some(
                                    format!("RequestRecord {request_id} was not found"),
                                )),
                                other => BaseError::DatabaseFatal(Some(format!(
                                    "Failed to read request record {request_id}: {other}"
                                ))),
                            })
                    })
                })
            })
            .await
    }

    pub(crate) async fn load_request_ids_by_record_ids(
        database: &DatabaseRuntime,
        record_ids: &[i64],
    ) -> Result<BTreeMap<i64, String>, CreditAccountRepositoryError> {
        if record_ids.is_empty() {
            return Ok(BTreeMap::new());
        }

        let record_ids = record_ids.to_vec();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = request_record::table
                            .filter(request_record::dsl::record_id.eq_any(record_ids))
                            .select((
                                request_record::dsl::record_id,
                                request_record::dsl::request_id,
                            ));
                        diesel_async::RunQueryDsl::load::<(i64, String)>(query, &mut **conn)
                            .await
                            .map(|rows| rows.into_iter().collect())
                            .map_err(|source| CreditAccountRepositoryError::Database {
                                operation: "load request IDs for credit transactions",
                                source,
                            })
                    })
                })
            })
            .await
    }

    pub(crate) async fn get_with_usage_fact_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<(RequestRecordRow, Option<UsageFact>)> {
        let row = Self::get_by_request_id(database, request_id).await?;
        let usage_fact =
            UsageFactRepository::load_for_request_record(database, row.record_id).await?;
        Ok((row, usage_fact))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn get_artifacts_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<Vec<PersistedRequestArtifactV4>> {
        Ok(Self::get_artifact_record_context(database, request_id)
            .await?
            .artifacts)
    }

    pub(crate) async fn get_artifact_record_context(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestArtifactRecordContext> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let record_query = request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select((
                                    request_record::dsl::record_id,
                                    request_record::dsl::operation,
                                    request_record::dsl::actual_response_mode,
                                    request_record::dsl::downstream_http_status,
                                ));
                            let (
                                request_record_id,
                                operation,
                                actual_response_mode,
                                downstream_http_status,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                RequestOperation,
                                ActualResponseMode,
                                Option<i32>,
                            )>(record_query, &mut **conn)
                            .await
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => BaseError::NotFound(Some(
                                    format!("RequestRecord {request_id} was not found"),
                                )),
                                other => BaseError::DatabaseFatal(Some(format!(
                                    "Failed to resolve request Artifact owner {request_id}: {other}"
                                ))),
                            })?;
                            let artifact_query = request_artifact::table
                                .filter(
                                    request_artifact::dsl::request_record_id.eq(request_record_id),
                                )
                                .order(request_artifact::dsl::artifact_kind.asc())
                                .select(RequestArtifactRowDb::as_select());
                            let mut artifacts = diesel_async::RunQueryDsl::load::<
                                RequestArtifactRowDb,
                            >(
                                artifact_query, &mut **conn
                            )
                            .await
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to read request Artifact metadata {request_id}: {error}"
                                )))
                            })?
                            .into_iter()
                            .map(|row| {
                                row.from_db()
                                    .try_into_persisted(request_id.clone())
                                    .map_err(|_| {
                                        BaseError::DatabaseFatal(Some(format!(
                                            "Request Artifact metadata {request_id} is invalid"
                                        )))
                                    })
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                            artifacts.sort_by_key(|artifact| {
                                artifact.initial_manifest.artifact_kind().canonical_order()
                            });
                            Ok(RequestArtifactRecordContext {
                                operation,
                                actual_response_mode,
                                downstream_http_status,
                                artifacts,
                            })
                        }
                    )
                })
            })
            .await
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn get_artifact_by_request_and_kind(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
    ) -> DbResult<Option<PersistedRequestArtifactV4>> {
        let request_id = request_id.as_str().to_string();
        let artifacts = Self::get_artifacts_by_request_id(database, &request_id).await?;
        Ok(artifacts
            .into_iter()
            .find(|artifact| artifact.initial_manifest.artifact_kind() == artifact_kind))
    }

    pub(crate) async fn final_artifact_reference_exists(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
    ) -> DbResult<bool> {
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let record_id = diesel_async::RunQueryDsl::first::<i64>(
                                request_record::table
                                    .filter(request_record::dsl::request_id.eq(&request_id))
                                    .select(request_record::dsl::record_id),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to resolve request Artifact owner: {error}"
                                )))
                            })?;
                            let Some(record_id) = record_id else {
                                return Ok(false);
                            };
                            diesel_async::RunQueryDsl::first::<i64>(
                                request_artifact::table
                                    .filter(request_artifact::dsl::request_record_id.eq(record_id))
                                    .filter(
                                        request_artifact::dsl::artifact_kind
                                            .eq(artifact_kind.as_str()),
                                    )
                                    .filter(request_artifact::dsl::capture_outcome.eq_any([
                                        ArtifactCaptureOutcomeV4::Complete.as_str(),
                                        ArtifactCaptureOutcomeV4::Partial.as_str(),
                                    ]))
                                    .select(request_artifact::dsl::request_record_id),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map(|value| value.is_some())
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to check request Artifact ownership: {error}"
                                )))
                            })
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn transition_artifact_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        expected_state: ArtifactObjectStateV4,
        next_state: ArtifactObjectStateV4,
        updated_at: i64,
    ) -> DbResult<bool> {
        if !expected_state.can_transition_to(next_state) || updated_at < 0 {
            return Err(BaseError::InternalServerError(Some(
                "Request Artifact lifecycle transition is invalid".to_string(),
            )));
        }
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let record_id = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to resolve request Artifact lifecycle owner: {error}"
                            )))
                        })?;
                        let Some(record_id) = record_id else {
                            return Ok(false);
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                request_artifact::table
                                    .filter(request_artifact::dsl::request_record_id.eq(record_id))
                                    .filter(
                                        request_artifact::dsl::artifact_kind
                                            .eq(artifact_kind.as_str()),
                                    )
                                    .filter(
                                        request_artifact::dsl::object_state
                                            .eq(expected_state.as_str()),
                                    ),
                            )
                            .set((
                                request_artifact::dsl::object_state.eq(next_state.as_str()),
                                request_artifact::dsl::object_state_updated_at.eq(updated_at),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map(|updated| updated == 1)
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to update request Artifact lifecycle: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub(crate) async fn verify_artifact_state(
        database: &DatabaseRuntime,
        request_id: &RequestRecordId,
        artifact_kind: ArtifactKindV4,
        expected_state: ArtifactObjectStateV4,
        verified_at: i64,
    ) -> DbResult<bool> {
        if !matches!(
            expected_state,
            ArtifactObjectStateV4::Present | ArtifactObjectStateV4::Missing
        ) || verified_at < 0
        {
            return Err(BaseError::InternalServerError(Some(
                "Request Artifact verification transition is invalid".to_string(),
            )));
        }
        let request_id = request_id.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let record_id = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to resolve request Artifact verification owner: {error}"
                            )))
                        })?;
                        let Some(record_id) = record_id else {
                            return Ok(false);
                        };
                        let target = request_artifact::table
                            .filter(request_artifact::dsl::request_record_id.eq(record_id))
                            .filter(request_artifact::dsl::artifact_kind.eq(artifact_kind.as_str()))
                            .filter(request_artifact::dsl::object_state.eq(expected_state.as_str()))
                            .filter(
                                request_artifact::dsl::last_verified_at
                                    .is_null()
                                    .or(request_artifact::dsl::last_verified_at.le(verified_at)),
                            );
                        let updated = if expected_state == ArtifactObjectStateV4::Missing {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(target.filter(
                                    request_artifact::dsl::object_state_updated_at.le(verified_at),
                                ))
                                .set((
                                    request_artifact::dsl::object_state
                                        .eq(ArtifactObjectStateV4::Present.as_str()),
                                    request_artifact::dsl::object_state_updated_at.eq(verified_at),
                                    request_artifact::dsl::last_verified_at.eq(Some(verified_at)),
                                )),
                                &mut **conn,
                            )
                            .await
                        } else {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(target).set(
                                    request_artifact::dsl::last_verified_at.eq(Some(verified_at)),
                                ),
                                &mut **conn,
                            )
                            .await
                        };
                        updated.map(|updated| updated == 1).map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to verify request Artifact lifecycle: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    pub(crate) async fn list_present_artifacts(
        database: &DatabaseRuntime,
        cursor: Option<ArtifactLifecycleCursor>,
        limit: usize,
    ) -> DbResult<Vec<ArtifactLifecycleRecord>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(limit).map_err(|_| {
            BaseError::InternalServerError(Some(
                "Request Artifact lifecycle batch is too large".to_string(),
            ))
        })?;
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(artifact_postgres_model, artifact_sqlite_model),
                        {
                            let mut query = request_artifact::table
                                .filter(
                                    request_artifact::dsl::object_state
                                        .eq(ArtifactObjectStateV4::Present.as_str()),
                                )
                                .order((
                                    request_artifact::dsl::request_record_id.asc(),
                                    request_artifact::dsl::artifact_kind.asc(),
                                ))
                                .into_boxed();
                            if let Some(cursor) = cursor {
                                query = query.filter(
                                    request_artifact::dsl::request_record_id
                                        .gt(cursor.request_record_id)
                                        .or(request_artifact::dsl::request_record_id
                                            .eq(cursor.request_record_id)
                                            .and(
                                                request_artifact::dsl::artifact_kind
                                                    .gt(cursor.artifact_kind.as_str()),
                                            )),
                                );
                            }
                            let rows = diesel_async::RunQueryDsl::load::<RequestArtifactRowDb>(
                                query.limit(limit).select(RequestArtifactRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to list request Artifact lifecycle rows: {error}"
                                )))
                            })?;
                            let mut result = Vec::with_capacity(rows.len());
                            for row in rows {
                                let row = row.from_db();
                                let request_id = diesel_async::RunQueryDsl::first::<String>(
                                    request_record::table
                                        .find(row.request_record_id)
                                        .select(request_record::dsl::request_id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to resolve request Artifact lifecycle identity: {error}"
                                    )))
                                })?;
                                let request_id = RequestRecordId::parse(request_id).map_err(|_| {
                                    BaseError::DatabaseFatal(Some(
                                        "Request Artifact lifecycle identity is invalid".to_string(),
                                    ))
                                })?;
                                let artifact = row
                                    .try_into_persisted(request_id.as_str().to_string())
                                    .map_err(|_| {
                                        BaseError::DatabaseFatal(Some(
                                            "Request Artifact lifecycle metadata is invalid".to_string(),
                                        ))
                                    })?;
                                result.push(ArtifactLifecycleRecord {
                                    request_id,
                                    artifact,
                                });
                            }
                            Ok(result)
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn artifact_backend_mismatch_exists(
        database: &DatabaseRuntime,
        selected_backend: ArtifactStorageBackendV4,
    ) -> DbResult<bool> {
        let selected_backend = selected_backend.as_str().to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i64>(
                            request_artifact::table
                                .filter(request_artifact::dsl::storage_backend.is_not_null())
                                .filter(
                                    request_artifact::dsl::storage_backend
                                        .ne(Some(selected_backend)),
                                )
                                .select(request_artifact::dsl::request_record_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.is_some())
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to validate request Artifact backend consistency: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    async fn load_diagnostic_rows(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<LoadedRequestDiagnosticRows> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(diagnostic_postgres_model, diagnostic_sqlite_model),
                        {
                            let query = request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select((
                                    request_record::dsl::downstream_protocol,
                                    request_record::dsl::actual_response_mode,
                                    request_record::dsl::upstream_protocol,
                                    request_record::dsl::upstream_http_status,
                                    request_record::dsl::terminal_stage,
                                ));
                            let record_context = diesel_async::RunQueryDsl::first::<(
                                DownstreamProtocol,
                                ActualResponseMode,
                                Option<UpstreamProtocol>,
                                Option<i32>,
                                ExecutionStage,
                            )>(query, &mut **conn)
                            .await
                            .map(
                                |(
                                    downstream_protocol,
                                    actual_response_mode,
                                    upstream_protocol,
                                    upstream_http_status,
                                    terminal_stage,
                                )| RequestDiagnosticRecordContext {
                                    downstream_protocol,
                                    actual_response_mode,
                                    upstream_protocol,
                                    upstream_http_status,
                                    terminal_stage,
                                },
                            )
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => BaseError::NotFound(Some(
                                    format!("RequestRecord {request_id} was not found"),
                                )),
                                other => BaseError::DatabaseFatal(Some(format!(
                                    "Failed to locate RequestRecord {request_id}: {other}"
                                ))),
                            })?;

                            let query = request_diagnostic_event::table
                                .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                                .order(request_diagnostic_event::dsl::sequence.asc())
                                .select(RequestDiagnosticEventRowDb::as_select());
                            let events = diesel_async::RunQueryDsl::load::<
                                RequestDiagnosticEventRowDb,
                            >(query, &mut **conn)
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(RequestDiagnosticEventRowDb::from_db)
                                    .collect::<Vec<_>>()
                            })
                            .map_err(|error| {
                                BaseError::DatabaseFatal(Some(format!(
                                    "Failed to read diagnostic events for {request_id}: {error}"
                                )))
                            })?;
                            let event_ids = events
                                .iter()
                                .map(|event| event.event_id)
                                .collect::<Vec<_>>();
                            macro_rules! load_test_detail_rows {
                                ($table:ident, $row:ident, $label:literal) => {{
                                    if event_ids.is_empty() {
                                        Vec::new()
                                    } else {
                                        let query = $table::table
                                            .filter($table::dsl::event_id.eq_any(&event_ids))
                                            .select($row::as_select());
                                        diesel_async::RunQueryDsl::load::<$row>(query, &mut **conn)
                                            .await
                                            .map(|rows| {
                                                rows.into_iter()
                                                    .map($row::from_db)
                                                    .collect::<Vec<_>>()
                                            })
                                            .map_err(|error| {
                                                BaseError::DatabaseFatal(Some(format!(
                                                    "Failed to read diagnostic {} rows for {request_id}: {error}",
                                                    $label
                                                )))
                                            })?
                                    }
                                }};
                            }
                            let sources = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_source::table
                                    .filter(
                                        request_diagnostic_source::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticSourceRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticSourceRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticSourceRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic source rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let acls = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_acl::table
                                    .filter(
                                        request_diagnostic_acl::dsl::event_id.eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticAclRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<RequestDiagnosticAclRowDb>(
                                    query,
                                    &mut **conn,
                                )
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticAclRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic ACL rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let governance = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_governance::table
                                    .filter(
                                        request_diagnostic_governance::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticGovernanceRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticGovernanceRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticGovernanceRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic Governance rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let usage = load_test_detail_rows!(
                                request_diagnostic_usage,
                                RequestDiagnosticUsageRowDb,
                                "Usage"
                            );
                            let billing = load_test_detail_rows!(
                                request_diagnostic_billing,
                                RequestDiagnosticBillingRowDb,
                                "Billing"
                            );
                            let provider_keys = if event_ids.is_empty() {
                                Vec::new()
                            } else {
                                let query = request_diagnostic_provider_key::table
                                    .filter(
                                        request_diagnostic_provider_key::dsl::event_id
                                            .eq_any(&event_ids),
                                    )
                                    .select(RequestDiagnosticProviderKeyRowDb::as_select());
                                diesel_async::RunQueryDsl::load::<
                                    RequestDiagnosticProviderKeyRowDb,
                                >(query, &mut **conn)
                                .await
                                .map(|rows| {
                                    rows.into_iter()
                                        .map(RequestDiagnosticProviderKeyRowDb::from_db)
                                        .collect::<Vec<_>>()
                                })
                                .map_err(|error| {
                                    BaseError::DatabaseFatal(Some(format!(
                                        "Failed to read diagnostic Provider Key rows for {request_id}: {error}"
                                    )))
                                })?
                            };
                            let patch_evaluations = load_test_detail_rows!(
                                request_diagnostic_patch_evaluation,
                                RequestDiagnosticPatchEvaluationRowDb,
                                "Patch evaluation"
                            );
                            let patch_layers = load_test_detail_rows!(
                                request_diagnostic_patch_layer,
                                RequestDiagnosticPatchLayerRowDb,
                                "Patch layer"
                            );
                            let patch_rules = load_test_detail_rows!(
                                request_diagnostic_patch_rule,
                                RequestDiagnosticPatchRuleRowDb,
                                "Patch rule"
                            );
                            let patch_conflicts = load_test_detail_rows!(
                                request_diagnostic_patch_conflict,
                                RequestDiagnosticPatchConflictRowDb,
                                "Patch conflict"
                            );
                            let transform_segments = load_test_detail_rows!(
                                request_diagnostic_transform_segment,
                                RequestDiagnosticTransformSegmentRowDb,
                                "Transform segment"
                            );
                            let transform_issues = load_test_detail_rows!(
                                request_diagnostic_transform_issue,
                                RequestDiagnosticTransformIssueRowDb,
                                "Transform Issue"
                            );
                            let truncations = load_test_detail_rows!(
                                request_diagnostic_truncation,
                                RequestDiagnosticTruncationRowDb,
                                "truncation"
                            );
                            Ok(LoadedRequestDiagnosticRows {
                                record_context,
                                events,
                                sources,
                                acls,
                                governance,
                                usage,
                                billing,
                                provider_keys,
                                patch_evaluations,
                                patch_layers,
                                patch_rules,
                                patch_conflicts,
                                transform_segments,
                                transform_issues,
                                truncations,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub(crate) async fn get_diagnostics_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<RequestDiagnosticTimeline> {
        let loaded = Self::load_diagnostic_rows(database, request_id).await?;
        reconstruct_request_diagnostics(
            request_id.to_string(),
            loaded.record_context,
            loaded.events,
            RequestDiagnosticDetailRows {
                sources: loaded.sources,
                acls: loaded.acls,
                governance: loaded.governance,
                usage: loaded.usage,
                billing: loaded.billing,
                provider_keys: loaded.provider_keys,
                patch_evaluations: loaded.patch_evaluations,
                patch_layers: loaded.patch_layers,
                patch_rules: loaded.patch_rules,
                patch_conflicts: loaded.patch_conflicts,
                transform_segments: loaded.transform_segments,
                transform_issues: loaded.transform_issues,
                truncations: loaded.truncations,
            },
        )
        .map_err(|reconstruction| {
            error!(
                "request diagnostic reconstruction failed: request_id={}, reason={}",
                request_id,
                reconstruction.reason(),
            );
            BaseError::InternalServerError(Some("Request diagnostics are inconsistent".to_string()))
        })
    }

    #[cfg(test)]
    pub(crate) async fn get_diagnostic_rows_for_test(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<LoadedRequestDiagnosticRows> {
        Self::load_diagnostic_rows(database, request_id).await
    }

    #[cfg(test)]
    pub(crate) async fn delete_diagnostic_source_for_test(
        database: &DatabaseRuntime,
        event_id: i64,
    ) -> DbResult<usize> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::delete(
                            request_diagnostic_source::table
                                .filter(request_diagnostic_source::dsl::event_id.eq(event_id)),
                        );
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(BaseError::from)
                    })
                })
            })
            .await
    }

    pub(crate) async fn get_by_record_id_for_metrics(
        database: &DatabaseRuntime,
        record_id: i64,
    ) -> DbResult<RequestRecordRow> {
        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = request_record::table
                            .find(record_id)
                            .select(RequestRecordRowDb::as_select());
                        diesel_async::RunQueryDsl::first::<RequestRecordRowDb>(query, &mut **conn)
                            .await
                            .map(|row| row.from_db())
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => BaseError::NotFound(Some(
                                    format!("RequestRecord {record_id} was not found"),
                                )),
                                other => BaseError::DatabaseFatal(Some(format!(
                                    "Failed to read RequestRecord {record_id}: {other}"
                                ))),
                            })
                    })
                })
            })
            .await
    }

    pub(crate) async fn list(
        database: &DatabaseRuntime,
        request: RequestRecordListQuery,
    ) -> DbResult<RequestRecordListPage> {
        validate_filters(&request.filters)?;
        let limit = request.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(BaseError::ParamInvalid(Some(format!(
                "limit must be between 1 and {MAX_LIST_LIMIT}"
            ))));
        }
        let fingerprint = filters_fingerprint(&request.filters)?;
        let cursor = request
            .cursor
            .as_deref()
            .map(|value| decode_cursor(value, &fingerprint))
            .transpose()
            .map_err(cursor_error)?;
        let filters = request.filters;

        let mut page = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = request_record::table
                            .left_join(usage_fact::table)
                            .into_boxed();

                        if let Some(value) = filters.request_id.as_ref() {
                            query = query.filter(request_record::dsl::request_id.eq(value));
                        }
                        if let Some(value) = filters.client_request_id.as_ref() {
                            query = query
                                .filter(request_record::dsl::client_request_id.eq(Some(value)));
                        }
                        if let Some(value) = filters.api_key_id {
                            query = query.filter(request_record::dsl::api_key_id.eq(value));
                        }
                        if let Some(value) = filters.provider_id {
                            query = query.filter(request_record::dsl::provider_id.eq(Some(value)));
                        }
                        if let Some(value) = filters.model_id {
                            query = query.filter(request_record::dsl::model_id.eq(Some(value)));
                        }
                        if let Some(value) = filters.source_id {
                            query = query.filter(request_record::dsl::source_id.eq(Some(value)));
                        }
                        if let Some(value) = filters.provider_key_id {
                            query =
                                query.filter(request_record::dsl::provider_key_id.eq(Some(value)));
                        }
                        if let Some(value) = filters.operation {
                            query = query.filter(request_record::dsl::operation.eq(value));
                        }
                        if let Some(value) = filters.status {
                            query = query.filter(request_record::dsl::status.eq(value));
                        }
                        if let Some(value) = filters.stream_mode {
                            query = query.filter(request_record::dsl::stream_mode.eq(value));
                        }
                        if let Some(value) = filters.downstream_protocol {
                            query =
                                query.filter(request_record::dsl::downstream_protocol.eq(value));
                        }
                        if let Some(value) = filters.upstream_protocol {
                            query = query
                                .filter(request_record::dsl::upstream_protocol.eq(Some(value)));
                        }
                        if let Some(value) = filters.terminal_stage {
                            query = query.filter(request_record::dsl::terminal_stage.eq(value));
                        }
                        if let Some(value) = filters.visibility {
                            query = query.filter(request_record::dsl::visibility.eq(value));
                        }
                        if let Some(value) = filters.error_code {
                            query = query
                                .filter(request_record::dsl::error_code.eq(Some(value.as_str())));
                        }
                        if let Some(value) = filters.received_at_from {
                            query = query.filter(request_record::dsl::received_at.ge(value));
                        }
                        if let Some(value) = filters.received_at_to {
                            query = query.filter(request_record::dsl::received_at.le(value));
                        }
                        if let Some(value) = filters.total_duration_ms_min {
                            query = query.filter(request_record::dsl::total_duration_ms.ge(value));
                        }
                        if let Some(value) = filters.total_duration_ms_max {
                            query = query.filter(request_record::dsl::total_duration_ms.le(value));
                        }
                        if filters.known_token_lower_bound_min.is_some()
                            || filters.known_token_lower_bound_max.is_some()
                        {
                            query = query.filter(usage_fact::dsl::request_record_id.is_not_null());
                            let known_token_lower_bound =
                                diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                    "COALESCE(usage_fact.token_uncached_input_quantity, 0) + \
                                 COALESCE(usage_fact.token_cache_write_quantity, 0) + \
                                 COALESCE(usage_fact.token_cache_read_quantity, 0) + \
                                 COALESCE(usage_fact.token_output_quantity, 0)",
                                );
                            if let Some(value) = filters.known_token_lower_bound_min {
                                query = query.filter(known_token_lower_bound.ge(value));
                            }
                            if let Some(value) = filters.known_token_lower_bound_max {
                                let known_token_lower_bound =
                                    diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                        "COALESCE(usage_fact.token_uncached_input_quantity, 0) + \
                                     COALESCE(usage_fact.token_cache_write_quantity, 0) + \
                                     COALESCE(usage_fact.token_cache_read_quantity, 0) + \
                                     COALESCE(usage_fact.token_output_quantity, 0)",
                                    );
                                query = query.filter(known_token_lower_bound.le(value));
                            }
                        }
                        if let Some(cursor) = cursor {
                            query = query.filter(
                                request_record::dsl::received_at.lt(cursor.received_at).or(
                                    request_record::dsl::received_at
                                        .eq(cursor.received_at)
                                        .and(request_record::dsl::record_id.lt(cursor.record_id)),
                                ),
                            );
                        }

                        let query = query
                            .order((
                                request_record::dsl::received_at.desc(),
                                request_record::dsl::record_id.desc(),
                            ))
                            .limit(limit + 1)
                            .select(RequestRecordListRowDb::as_select());
                        let mut items = diesel_async::RunQueryDsl::load::<RequestRecordListRowDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(|row| row.from_db())
                                .collect::<Vec<_>>()
                        })
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "Failed to list request records: {error}"
                            )))
                        })?;

                        let has_more = items.len() > limit as usize;
                        if has_more {
                            items.pop();
                        }
                        let next_cursor = if has_more {
                            items.last().map(|item| {
                                encode_cursor(
                                    KeysetCursor {
                                        received_at: item.received_at,
                                        record_id: item.record_id,
                                    },
                                    &fingerprint,
                                )
                            })
                        } else {
                            None
                        }
                        .transpose()
                        .map_err(|error| BaseError::InternalServerError(Some(error.to_string())))?;

                        Ok(RequestRecordListPage {
                            items,
                            usage_facts: BTreeMap::new(),
                            next_cursor,
                        })
                    })
                })
            })
            .await?;
        let record_ids = page
            .items
            .iter()
            .map(RequestRecordListRow::record_id)
            .collect::<Vec<_>>();
        page.usage_facts =
            UsageFactRepository::load_for_request_records(database, &record_ids).await?;
        Ok(page)
    }
}

fn fail_if(
    actual: PersistEnvelopeFailpoint,
    expected: PersistEnvelopeFailpoint,
) -> Result<(), EvidenceTransactionError> {
    if actual == expected {
        Err(EvidenceTransactionError::Injected)
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_credit_persistence_basis(
    request_api_key_id: i64,
    context: &BillingContextSnapshot,
    settlement: &CreditSettlementDraft,
    transaction: Option<&CreditTransactionDraft>,
    mutation: &CreditProjectionMutationDraft,
    account: &CreditAccountRow,
    projection: &CreditBalanceProjectionRow,
    fx_fact: &FxRateFactRow,
    fx_observation: &FxRateObservationRow,
) -> Result<(), EvidenceTransactionError> {
    let credit = context
        .credit
        .as_ref()
        .ok_or(EvidenceTransactionError::Injected)?;
    let fx = context
        .fx
        .as_ref()
        .ok_or(EvidenceTransactionError::Injected)?;
    let frozen_unknown = i64::try_from(credit.facts.unknown_exposure_count)
        .map_err(|_| EvidenceTransactionError::Injected)?;
    let account_lifecycle_matches_admission = credit.facts.status == CreditAccountStatus::Open
        && match account.status {
            CreditAccountStatus::Open => {
                account.revision == credit.facts.revision.account && account.closed_at.is_none()
            }
            CreditAccountStatus::Closed => {
                credit.facts.revision.account.checked_add(1) == Some(account.revision)
                    && account.closed_at.is_some()
            }
        };
    if context.billing_mode != crate::schema::enum_def::BillingMode::Metered
        || account.id != settlement.credit_account_id
        || account.id != credit.facts.account_id
        || account.api_key_id != request_api_key_id
        || account.api_key_id != credit.facts.api_key_id
        || account.currency != settlement.account_currency
        || account.currency != credit.facts.currency
        || !account_lifecycle_matches_admission
        || projection.credit_account_id != account.id
        || projection.revision < 0
        || projection.revision < credit.facts.revision.projection
        || projection.consumed_amount_picos < 0
        || projection.unknown_exposure_count < 0
        || (projection.revision == 0 && projection.last_transaction_id.is_some())
        || (projection.revision == credit.facts.revision.projection
            && (projection.available_amount_picos != credit.facts.available_amount_picos
                || projection.consumed_amount_picos != credit.facts.consumed_amount_picos
                || projection.unknown_exposure_count != frozen_unknown))
    {
        return Err(EvidenceTransactionError::Injected);
    }

    let expected_transaction_amount = settlement
        .converted_amount_picos
        .filter(|amount| *amount > 0)
        .and_then(|amount| amount.checked_neg());
    if transaction.map(|draft| (draft.kind, draft.amount_picos))
        != expected_transaction_amount.map(|amount| (CreditTransactionKind::CostDebit, amount))
        || mutation.available_amount_delta_picos
            != settlement
                .converted_amount_picos
                .unwrap_or_default()
                .checked_neg()
                .ok_or(EvidenceTransactionError::Injected)?
        || mutation.consumed_amount_delta_picos
            != settlement.converted_amount_picos.unwrap_or_default()
        || mutation.unknown_exposure_delta != settlement.unknown_exposure_delta
    {
        return Err(EvidenceTransactionError::Injected);
    }

    if fx.fact_id != settlement.fx_rate_fact_id
        || fx_fact.id != fx.fact_id
        || fx_fact.observation_id != fx.observation_id
        || fx_observation.id != fx.observation_id
        || fx_observation.provider != fx.provider
        || fx_observation.provider_date != fx.provider_date
        || fx_observation.published_at != fx.published_at
        || fx_observation.fetched_at != fx.fetched_at
        || fx_observation.created_at != fx.created_at
        || fx_fact.provider_date != fx.provider_date
        || fx_fact.published_at != fx.published_at
        || fx_fact.effective_at != fx.effective_at
        || fx.published_at > context.pricing_at
        || fx.fetched_at > context.pricing_at
        || fx.effective_at > context.pricing_at
        || fx.created_at > context.pricing_at
        || fx.account_currency.as_str() != account.currency.as_str()
    {
        return Err(EvidenceTransactionError::Injected);
    }
    if fx.readiness_anchor_only {
        if fx.source_currency != fx.account_currency
            || fx.ratio.numerator() != 1
            || fx.ratio.denominator() != 1
            || fx.derivation.is_some()
        {
            return Err(EvidenceTransactionError::Injected);
        }
    } else if fx_fact.base_currency != fx.source_currency.as_str()
        || fx_fact.quote_currency != fx.account_currency.as_str()
        || fx_fact.rate_numerator != fx.ratio.numerator()
        || fx_fact.rate_denominator != fx.ratio.denominator()
        || fx.derivation != Some(fx_fact.derivation)
    {
        return Err(EvidenceTransactionError::Injected);
    }
    Ok(())
}

fn apply_credit_projection_mutation(
    projection: &mut CreditBalanceProjectionRow,
    mutation: &CreditProjectionMutationDraft,
    transaction_id: Option<i64>,
    persisted_at: i64,
) -> Result<(), EvidenceTransactionError> {
    projection.revision = projection
        .revision
        .checked_add(1)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.available_amount_picos = projection
        .available_amount_picos
        .checked_add(mutation.available_amount_delta_picos)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.consumed_amount_picos = projection
        .consumed_amount_picos
        .checked_add(mutation.consumed_amount_delta_picos)
        .ok_or(EvidenceTransactionError::Injected)?;
    projection.unknown_exposure_count = projection
        .unknown_exposure_count
        .checked_add(
            i64::try_from(mutation.unknown_exposure_delta)
                .map_err(|_| EvidenceTransactionError::Injected)?,
        )
        .ok_or(EvidenceTransactionError::Injected)?;
    if projection.consumed_amount_picos < 0 || projection.unknown_exposure_count < 0 {
        return Err(EvidenceTransactionError::Injected);
    }
    if let Some(transaction_id) = transaction_id {
        projection.last_transaction_id = Some(transaction_id);
    }
    projection.updated_at = projection.updated_at.max(persisted_at);
    Ok(())
}

fn credit_account_snapshot(
    account: CreditAccountRow,
    projection: CreditBalanceProjectionRow,
) -> Result<CreditAccountSnapshot, EvidenceTransactionError> {
    if account.id <= 0
        || account.api_key_id <= 0
        || account.revision < 0
        || account.created_at < 0
        || account.updated_at < account.created_at
        || projection.credit_account_id != account.id
        || projection.revision < 0
        || projection.consumed_amount_picos < 0
        || projection.updated_at < 0
        || (projection.revision == 0 && projection.last_transaction_id.is_some())
    {
        return Err(EvidenceTransactionError::Injected);
    }
    Ok(CreditAccountSnapshot {
        id: account.id,
        api_key_id: account.api_key_id,
        currency: account.currency,
        status: account.status,
        revision: account.revision,
        created_at: account.created_at,
        updated_at: account.updated_at,
        closed_at: account.closed_at,
        projection: CreditProjectionSnapshot {
            credit_account_id: projection.credit_account_id,
            revision: projection.revision,
            available_amount_picos: projection.available_amount_picos,
            consumed_amount_picos: projection.consumed_amount_picos,
            unknown_exposure_count: u64::try_from(projection.unknown_exposure_count)
                .map_err(|_| EvidenceTransactionError::Injected)?,
            last_transaction_id: projection.last_transaction_id,
            updated_at: projection.updated_at,
        },
    })
}

fn outcome_for_receipt(
    receipt: &RequestEvidenceEnvelopeReceiptRow,
    expected_schema_version: i32,
    expected_content_sha256: &str,
    expected_diagnostic_event_count: i32,
    expected_artifact_count: i32,
    expected_usage_fact_present: bool,
    expected_cost_fact_present: bool,
    expected_credit_settlement_present: bool,
    expected_credit_transaction_count: i32,
) -> PersistOutcome {
    if receipt.schema_version == expected_schema_version
        && receipt.content_sha256 == expected_content_sha256
        && receipt.diagnostic_event_count == expected_diagnostic_event_count
        && receipt.artifact_count == expected_artifact_count
        && receipt.usage_fact_present == expected_usage_fact_present
        && receipt.cost_fact_present == expected_cost_fact_present
        && receipt.credit_settlement_present == expected_credit_settlement_present
        && receipt.credit_transaction_count == expected_credit_transaction_count
    {
        PersistOutcome::AlreadyPersisted {
            request_record_id: receipt.request_record_id,
        }
    } else {
        PersistOutcome::Conflict {
            existing_request_record_id: receipt.request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        }
    }
}

fn is_unique_violation(error: &EvidenceTransactionError) -> bool {
    matches!(
        error,
        EvidenceTransactionError::Diesel(diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ))
    )
}

fn classify_transaction_error(
    error: EvidenceTransactionError,
    backend: DatabaseBackendKind,
) -> EvidencePersistenceError {
    match error {
        EvidenceTransactionError::Diesel(error) => classify_diesel_error(error, backend),
        EvidenceTransactionError::Injected => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Invariant,
        },
    }
}

fn classify_diesel_error(
    error: diesel::result::Error,
    backend: DatabaseBackendKind,
) -> EvidencePersistenceError {
    use diesel::result::{DatabaseErrorKind, Error};

    match error {
        Error::DatabaseError(DatabaseErrorKind::SerializationFailure, _) => {
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SerializationFailure,
            }
        }
        Error::DatabaseError(
            DatabaseErrorKind::ClosedConnection | DatabaseErrorKind::UnableToSendCommand,
            _,
        )
        | Error::BrokenTransactionManager
        | Error::RollbackErrorOnCommit { .. } => EvidencePersistenceError::Transient {
            category: EvidenceErrorCategory::Connection,
        },
        Error::DatabaseError(DatabaseErrorKind::Unknown, information)
            if backend == DatabaseBackendKind::Sqlite
                && is_sqlite_busy_or_locked(information.message()) =>
        {
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SqliteBusy,
            }
        }
        Error::DatabaseError(DatabaseErrorKind::ReadOnlyTransaction, _) => {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::ReadOnly,
            }
        }
        Error::DatabaseError(
            DatabaseErrorKind::UniqueViolation
            | DatabaseErrorKind::ForeignKeyViolation
            | DatabaseErrorKind::RestrictViolation
            | DatabaseErrorKind::NotNullViolation
            | DatabaseErrorKind::CheckViolation
            | DatabaseErrorKind::ExclusionViolation,
            _,
        ) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Constraint,
        },
        Error::InvalidCString(_) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Validation,
        },
        Error::SerializationError(_) | Error::DeserializationError(_) => {
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Encoding,
            }
        }
        Error::QueryBuilderError(_) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Query,
        },
        Error::NotFound
        | Error::RollbackTransaction
        | Error::AlreadyInTransaction
        | Error::NotInTransaction => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::Invariant,
        },
        Error::DatabaseError(_, _) => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::UnknownSafe,
        },
        _ => EvidencePersistenceError::Permanent {
            category: EvidenceErrorCategory::UnknownSafe,
        },
    }
}

fn is_sqlite_busy_or_locked(message: &str) -> bool {
    let message = message.trim().to_ascii_lowercase();
    message == "database is locked"
        || message.starts_with("database is locked:")
        || message == "database table is locked"
        || message.starts_with("database table is locked:")
        || message == "database is busy"
        || message.starts_with("database is busy:")
}

#[cfg(test)]
fn map_insert_error(error: diesel::result::Error) -> BaseError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => BaseError::DatabaseDup(Some(
            "request_id already has an immutable RequestRecord".to_string(),
        )),
        other => {
            BaseError::DatabaseFatal(Some(format!("Failed to insert request record: {other}")))
        }
    }
}

impl TryFrom<&DomainRequestRecord> for NewRequestRecordRow {
    type Error = BaseError;

    fn try_from(record: &DomainRequestRecord) -> Result<Self, Self::Error> {
        let target = record.target.as_ref();
        let source = target.and_then(|target| target.source.as_ref());
        let provider_key = source.and_then(|source| source.provider_key.as_ref());
        let error = record.outcome.error.as_ref();

        let (
            downstream_request_url,
            downstream_request_url_truncated,
            downstream_request_url_original_bytes,
        ) = url_columns(record.downstream_request_url.as_ref())?;
        let (source_base_url, source_base_url_truncated, source_base_url_original_bytes) =
            url_columns(source.and_then(|source| source.base_url.as_ref()))?;
        let (
            upstream_request_url,
            upstream_request_url_truncated,
            upstream_request_url_original_bytes,
        ) = url_columns(
            record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.request_url.as_ref()),
        )?;

        Ok(Self {
            request_id: record.request_id.as_str().to_string(),
            client_request_id: record.client_request_id.clone(),
            api_key_id: record.api_key.id,
            api_key_name: record.api_key.name.clone(),
            api_key_prefix: record.api_key.key_prefix.clone(),
            api_key_last4: record.api_key.key_last4.clone(),
            client_ip: record.client_ip.clone(),
            operation: record.operation,
            downstream_protocol: record.downstream_protocol,
            stream_mode: record.stream_mode,
            downstream_method: record.downstream_method.clone(),
            downstream_request_url,
            downstream_request_url_truncated,
            downstream_request_url_original_bytes,
            requested_model_name: record.requested_model_name.clone(),
            base_requested_model_name: record.base_requested_model_name.clone(),
            resolved_patch_suffix: record.resolved_patch_suffix.clone(),
            provider_id: target.map(|target| target.provider.id),
            provider_key: target.map(|target| target.provider.provider_key.clone()),
            provider_name: target.map(|target| target.provider.name.clone()),
            model_id: target.map(|target| target.model.id),
            model_name: target.map(|target| target.model.name.clone()),
            real_model_name: target.map(|target| target.model.real_model_name.clone()),
            model_kind: target.map(|target| target.model.model_kind),
            source_id: source.map(|source| source.id),
            source_profile_type: source.map(|source| source.profile_type),
            source_base_url,
            source_base_url_truncated,
            source_base_url_original_bytes,
            upstream_protocol: source.map(|source| source.upstream_protocol),
            source_selection_reason: source
                .map(|source| source.selection_reason.as_key().to_string()),
            provider_key_id: provider_key.map(|provider_key| provider_key.id),
            provider_key_prefix: provider_key.map(|provider_key| provider_key.key_prefix.clone()),
            provider_key_last4: provider_key.map(|provider_key| provider_key.key_last4.clone()),
            upstream_method: record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.method.clone()),
            upstream_request_url,
            upstream_request_url_truncated,
            upstream_request_url_original_bytes,
            upstream_http_status: record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.http_status)
                .map(i32::from),
            upstream_outcome: record.upstream_outcome,
            actual_response_mode: record.actual_response_mode,
            downstream_http_status: record.downstream_http_status.map(i32::from),
            status: record.outcome.status,
            terminal_stage: record.outcome.stage,
            visibility: record.outcome.visibility,
            error_code: error.map(|error| error.code.as_str().to_string()),
            error_http_status: error.map(|error| i32::from(error.http_status)),
            timeout_phase: error.and_then(|error| error.timeout_phase),
            retry_after_seconds: error
                .and_then(|error| error.retry_after_seconds)
                .map(|value| checked_i64(value, "retry_after_seconds"))
                .transpose()?,
            error_summary: error.map(|error| error.summary.value().to_string()),
            error_summary_truncated: error.map(|error| error.summary.truncated()),
            error_summary_original_bytes: error
                .map(|error| checked_i64(error.summary.original_bytes(), "error_summary"))
                .transpose()?,
            received_at: record.timing.received_at,
            completed_at: record.timing.completed_at,
            total_duration_ms: record.timing.total_duration_ms,
            upstream_request_sent_after_ms: record.timing.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: record.timing.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: record.timing.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: record.timing.first_response_body_after_ms,
            first_token_after_ms: record.timing.first_token_after_ms,
            max_upstream_response_idle_ms: record.timing.max_upstream_response_idle_ms,
        })
    }
}

fn url_columns(
    url: Option<&UrlSnapshot>,
) -> Result<(Option<String>, Option<bool>, Option<i64>), BaseError> {
    url.map(|url| {
        Ok((
            Some(url.value().to_string()),
            Some(url.truncated()),
            Some(checked_i64(url.original_bytes(), "url")?),
        ))
    })
    .unwrap_or(Ok((None, None, None)))
}

fn checked_i64<T>(value: T, field: &'static str) -> Result<i64, BaseError>
where
    T: TryInto<i64>,
{
    value.try_into().map_err(|_| {
        BaseError::InternalServerError(Some(format!("RequestRecord {field} does not fit BIGINT")))
    })
}

fn validate_filters(filters: &RequestRecordListFilters) -> DbResult<()> {
    for (minimum, maximum, name) in [
        (
            filters.received_at_from,
            filters.received_at_to,
            "received_at",
        ),
        (
            filters.total_duration_ms_min,
            filters.total_duration_ms_max,
            "total_duration_ms",
        ),
        (
            filters.known_token_lower_bound_min,
            filters.known_token_lower_bound_max,
            "known_token_lower_bound",
        ),
    ] {
        if minimum.is_some_and(|value| value < 0) || maximum.is_some_and(|value| value < 0) {
            return Err(BaseError::ParamInvalid(Some(format!(
                "{name} range must be non-negative"
            ))));
        }
        if let (Some(minimum), Some(maximum)) = (minimum, maximum)
            && minimum > maximum
        {
            return Err(BaseError::ParamInvalid(Some(format!(
                "{name} minimum must not exceed maximum"
            ))));
        }
    }
    Ok(())
}

fn filters_fingerprint(filters: &RequestRecordListFilters) -> DbResult<String> {
    let mut canonical = BTreeMap::<&str, serde_json::Value>::new();
    macro_rules! include_filter {
        ($name:literal, $value:expr) => {
            if let Some(value) = $value {
                canonical.insert(
                    $name,
                    serde_json::to_value(value).map_err(|error| {
                        BaseError::InternalServerError(Some(format!(
                            "Failed to canonicalize request record filters: {error}"
                        )))
                    })?,
                );
            }
        };
    }

    include_filter!("api_key_id", filters.api_key_id);
    include_filter!("client_request_id", filters.client_request_id.as_ref());
    include_filter!("downstream_protocol", filters.downstream_protocol);
    include_filter!("error_code", filters.error_code);
    include_filter!("model_id", filters.model_id);
    include_filter!("operation", filters.operation);
    include_filter!("provider_id", filters.provider_id);
    include_filter!("provider_key_id", filters.provider_key_id);
    include_filter!("received_at_from", filters.received_at_from);
    include_filter!("received_at_to", filters.received_at_to);
    include_filter!("request_id", filters.request_id.as_ref());
    include_filter!("source_id", filters.source_id);
    include_filter!("status", filters.status);
    include_filter!("stream_mode", filters.stream_mode);
    include_filter!("terminal_stage", filters.terminal_stage);
    include_filter!("total_duration_ms_max", filters.total_duration_ms_max);
    include_filter!("total_duration_ms_min", filters.total_duration_ms_min);
    include_filter!(
        "known_token_lower_bound_max",
        filters.known_token_lower_bound_max
    );
    include_filter!(
        "known_token_lower_bound_min",
        filters.known_token_lower_bound_min
    );
    include_filter!("upstream_protocol", filters.upstream_protocol);
    include_filter!("visibility", filters.visibility);

    let bytes = serde_json::to_vec(&canonical).map_err(|error| {
        BaseError::InternalServerError(Some(format!(
            "Failed to encode canonical request record filters: {error}"
        )))
    })?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn encode_cursor(cursor: KeysetCursor, fingerprint: &str) -> Result<String, CursorCodecError> {
    let payload = CursorPayload {
        version: CURSOR_VERSION,
        received_at: cursor.received_at,
        record_id: cursor.record_id,
        filters_fingerprint: fingerprint.to_string(),
    };
    serde_json::to_vec(&payload)
        .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
        .map_err(|_| CursorCodecError::InvalidPayload)
}

fn decode_cursor(value: &str, fingerprint: &str) -> Result<KeysetCursor, CursorCodecError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| CursorCodecError::InvalidEncoding)?;
    let payload = serde_json::from_slice::<CursorPayload>(&bytes)
        .map_err(|_| CursorCodecError::InvalidPayload)?;
    if payload.version != CURSOR_VERSION {
        return Err(CursorCodecError::UnsupportedVersion);
    }
    if payload.received_at < 0 || payload.record_id <= 0 {
        return Err(CursorCodecError::OutOfRange);
    }
    if payload.filters_fingerprint != fingerprint {
        return Err(CursorCodecError::FilterMismatch);
    }
    Ok(KeysetCursor {
        received_at: payload.received_at,
        record_id: payload.record_id,
    })
}

fn cursor_error(error: CursorCodecError) -> BaseError {
    BaseError::ParamInvalid(Some(error.to_string()))
}

#[cfg(test)]
pub(crate) fn success_record_fixture(request_id: &str, received_at: i64) -> DomainRequestRecord {
    use crate::service::{
        request_evidence::{
            ApiKeySnapshot, ModelSnapshot, ProviderKeySnapshot, ProviderSnapshot, RequestRecordId,
            RequestRecordInput, RequestTiming, RequestTimingInput, SourceSnapshot, TargetSnapshot,
            TerminalOutcome, UpstreamSnapshot, normalize_url,
        },
        source_selector::SourceSelectionReason,
    };

    let timing = RequestTiming::try_new(RequestTimingInput {
        received_at,
        total_duration_ms: 50,
        upstream_request_sent_after_ms: Some(10),
        upstream_response_headers_after_ms: Some(20),
        upstream_first_body_chunk_after_ms: Some(25),
        first_response_body_after_ms: Some(30),
        first_token_after_ms: None,
        max_upstream_response_idle_ms: Some(10),
    })
    .expect("request timing should be valid");
    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: Some(format!("client-{request_id}")),
        api_key: ApiKeySnapshot {
            id: 101,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions?token=secret"),
        requested_model_name: Some("gateway-model".to_string()),
        base_requested_model_name: Some("gateway-model".to_string()),
        resolved_patch_suffix: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 201,
                provider_key: "provider-key".to_string(),
                name: "deleted-later-provider".to_string(),
            },
            model: ModelSnapshot {
                id: 301,
                name: "gateway-model".to_string(),
                real_model_name: "upstream-model".to_string(),
                model_kind: ModelKind::Chat,
            },
            source: Some(SourceSnapshot {
                id: 401,
                profile_type: UpstreamProfileType::Openai,
                base_url: normalize_url("https://upstream.example/v1"),
                upstream_protocol: UpstreamProtocol::Openai,
                selection_reason: SourceSelectionReason::ProtocolMatch,
                provider_key: Some(ProviderKeySnapshot {
                    id: 501,
                    key_prefix: "sk-test".to_string(),
                    key_last4: "test".to_string(),
                }),
            }),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".to_string()),
            request_url: normalize_url(
                "https://upstream.example/v1/chat/completions?api_key=secret",
            ),
            http_status: Some(200),
        }),
        upstream_outcome: UpstreamOutcome::Succeeded,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing,
    })
    .expect("success record should be valid")
}

#[cfg(test)]
pub(crate) fn models_list_record_fixture(
    request_id: &str,
    received_at: i64,
) -> DomainRequestRecord {
    use crate::service::request_evidence::{
        ApiKeySnapshot, RequestRecordId, RequestRecordInput, RequestTiming, RequestTimingInput,
        TerminalOutcome, normalize_url,
    };

    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: None,
        api_key: ApiKeySnapshot {
            id: 101,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::ModelsList,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::NonStreaming,
        downstream_method: "GET".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/models"),
        requested_model_name: None,
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        target: None,
        upstream: None,
        upstream_outcome: UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 25,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("Models List timing should be valid"),
    })
    .expect("Models List record should be valid")
}

#[cfg(test)]
pub(crate) fn parse_error_record_fixture(
    request_id: &str,
    received_at: i64,
) -> DomainRequestRecord {
    use crate::service::request_evidence::{
        ApiKeySnapshot, ErrorFacts, RequestRecordId, RequestRecordInput, RequestTiming,
        RequestTimingInput, TerminalOutcome, normalize_url,
    };

    DomainRequestRecord::try_new(RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).expect("request id should be valid"),
        client_request_id: Some("parse-error-client".to_string()),
        api_key: ApiKeySnapshot {
            id: 101,
            name: "deleted-later-api-key".to_string(),
            key_prefix: "cyde".to_string(),
            key_last4: "last".to_string(),
        },
        client_ip: Some("127.0.0.1".to_string()),
        operation: RequestOperation::Generation,
        downstream_protocol: DownstreamProtocol::Openai,
        stream_mode: RequestStreamMode::Unknown,
        downstream_method: "POST".to_string(),
        downstream_request_url: normalize_url("/ai/openai/v1/chat/completions"),
        requested_model_name: None,
        base_requested_model_name: None,
        resolved_patch_suffix: None,
        target: None,
        upstream: None,
        upstream_outcome: UpstreamOutcome::NotDispatched,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(400),
        outcome: TerminalOutcome::error(
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::InvalidRequestError,
                400,
                None,
                None,
                "The request body is invalid.",
            )
            .expect("error facts should be valid"),
        )
        .expect("error outcome should be valid"),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at,
            total_duration_ms: 10,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("parse error timing should be valid"),
    })
    .expect("parse error record should be valid")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::future::join_all;

    use super::*;
    use crate::{
        cost::{
            rate_card::{
                CurrencyCode, PriceBandCandidate, PriceItemCandidate, RateCardConfigCandidate,
            },
            rating::{
                RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
                RatingContextState, RatingEngineInput, RatingRequestOutcome, ReportedCostEvidence,
                ReportedCostProfile, ReportedCostState, rate_cost_fact, rate_model_free_cost_fact,
            },
        },
        database::{
            TestDatabase,
            api_key::{ApiKey, CreateApiKeyPayload},
            api_key_rollup::{ApiKeyRollupDaily, ApiKeyRollupMonthly},
            cost_fact::CostFactRepository,
            credit_account::{CREDIT_PROJECTION_AUDIT_QUERY_COUNT, CreditAccountRepository},
            reported_cost_evidence::ReportedCostEvidenceRepository,
        },
        fx::FxRatio,
        schema::enum_def::{
            Action, BillingMode, CostNonBillableReason, FxRateDerivation, FxRateProvider,
        },
        service::artifact::{
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
            ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectStateV4,
            CompleteArtifactManifestInputV4, FailedArtifactManifestInputV4,
        },
        service::billing_context::{BILLING_CONTEXT_SCHEMA_VERSION, BillingFxSnapshot},
        service::request_evidence::{
            DiagnosticCollectorV3, ErrorFacts, EvidenceEnvelopeV11, MAX_DIAGNOSTIC_EVENTS_V3,
            RequestRecord, RequestRecordId, TerminalOutcome,
        },
        service::runtime::credit::{CreditRuntimeFacts, CreditRuntimeSnapshot},
        usage::{
            UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
            UsageProducerProfile,
        },
    };

    #[derive(Debug, PartialEq, Eq)]
    struct EvidenceStorageFacts {
        record_count: i64,
        usage_fact_count: i64,
        cost_fact_count: i64,
        cost_fact_line_count: i64,
        cost_fact_issue_count: i64,
        reported_cost_evidence_count: i64,
        receipt_count: i64,
        artifact_count: i64,
        receipt_schema_version: Option<i32>,
        receipt_artifact_count: Option<i32>,
        receipt_usage_fact_present: Option<bool>,
        receipt_cost_fact_present: Option<bool>,
        receipt_credit_settlement_present: Option<bool>,
        receipt_credit_transaction_count: Option<i32>,
        record_persisted_at: Option<i64>,
        receipt_persisted_at: Option<i64>,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct DiagnosticStorageFacts {
        event_count: i64,
        detail_count: i64,
        source_count: i64,
        acl_count: i64,
        governance_count: i64,
        usage_count: i64,
        provider_key_count: i64,
        patch_evaluation_count: i64,
        patch_layer_count: i64,
        patch_rule_count: i64,
        patch_conflict_count: i64,
        transform_segment_count: i64,
        transform_issue_count: i64,
        truncation_count: i64,
        receipt_event_count: Option<i32>,
        minimum_sequence: Option<i32>,
        maximum_sequence: Option<i32>,
    }

    #[derive(Debug, PartialEq, Eq)]
    struct ApiKeyRollupStorageFacts {
        daily_request_count: i64,
        daily_known_token_lower_bound: i64,
        daily_token_usage_gap_count: i64,
        monthly_request_count: i64,
        monthly_known_token_lower_bound: i64,
        monthly_token_usage_gap_count: i64,
    }

    fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
        success_record_fixture(request_id, received_at)
    }

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .expect("test RequestRecord should form a valid Envelope")
    }

    async fn create_rollup_api_key(database: &TestDatabase) -> i64 {
        ApiKey::create_test_aggregate(
            database.runtime().as_ref(),
            &CreateApiKeyPayload {
                name: "usage-fact-rollup-key".to_string(),
                description: None,
                default_action: Some(Action::Allow),
                is_enabled: Some(true),
                expires_at: None,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
                quota_daily_requests: None,
                quota_daily_tokens: None,
                quota_monthly_tokens: None,
                acl_rules: None,
                credit_account: crate::database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                    crate::credit::AccountCurrency::Cny,
                ),
            },
        )
        .await
        .expect("rollup test API key should be created")
        .detail
        .id
    }

    fn record_for_api_key(request_id: &str, received_at: i64, api_key_id: i64) -> RequestRecord {
        let mut record = success_record(request_id, received_at);
        record.api_key.id = api_key_id;
        record
    }

    fn usage_fact(
        profile: UsageProducerProfile,
        meters: &[(UsageMeter, i64)],
        finality: UsageFinality,
    ) -> UsageFact {
        let mut observation = UsageObservation::dispatched(profile);
        for (meter, quantity) in meters {
            observation
                .observe_meter(*meter, *quantity, UsageEvidenceSource::ProviderReported)
                .expect("usage meter fixture should be valid");
        }
        UsageFact::freeze(observation, finality)
            .expect("usage fixture should freeze")
            .fact
    }

    fn envelope_with_usage(record: RequestRecord, fact: Option<UsageFact>) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new_with_usage_fact(
            record.request_id.clone(),
            record,
            fact,
            Vec::new(),
            Vec::new(),
        )
        .expect("usage settlement fixture should form a valid Envelope")
    }

    fn rated_envelope_with_children(
        record: RequestRecord,
        diagnostics: Vec<crate::service::request_evidence::DiagnosticEventV3>,
        artifacts: Vec<ArtifactInitialManifestV4>,
    ) -> EvidenceEnvelopeV11 {
        let usage = usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenUncachedInput, 7)],
            UsageFinality::Final,
        );
        let target = record.target.as_ref().expect("rated fixture target");
        let source = target.source.as_ref().expect("rated fixture source");
        let pricing_at = record
            .timing
            .received_at
            .saturating_add(record.timing.upstream_request_sent_after_ms.unwrap_or(0));
        let rate_card_id = 701;
        let context = RatingContextSnapshot::try_new(
            pricing_at,
            target.provider.id,
            target.model.id,
            source.id,
            Some(
                RateCardBindingSnapshot::try_new(target.model.id, 3, rate_card_id)
                    .expect("binding fixture"),
            ),
            Some(
                RateCardVersionSnapshot::try_new(
                    rate_card_id,
                    702,
                    1,
                    4,
                    target.model.model_kind,
                    CurrencyCode::parse("USD").expect("currency fixture"),
                    record.timing.received_at,
                    RateCardConfigCandidate {
                        effective_from: Some(record.timing.received_at),
                        base: Some(PriceBandCandidate {
                            min_total_input_tokens: 0,
                            items: vec![
                                PriceItemCandidate {
                                    meter: UsageMeter::TokenUncachedInput,
                                    amount_picos: 11,
                                    pricing_quantity: 1,
                                    charge_trigger: None,
                                },
                                PriceItemCandidate {
                                    meter: UsageMeter::TokenOutput,
                                    amount_picos: 13,
                                    pricing_quantity: 1,
                                    charge_trigger: None,
                                },
                            ],
                        }),
                        tiers: Vec::new(),
                        tou_windows: Vec::new(),
                    },
                )
                .expect("version fixture"),
            ),
            None,
            RatingContextState::Resolved,
        )
        .expect("context fixture");
        let cost = rate_cost_fact(RatingEngineInput {
            request_outcome: RatingRequestOutcome::Succeeded,
            usage: &usage,
            context: Some(&context),
        })
        .expect("initial rating fixture");
        assert!(
            !cost.lines().is_empty(),
            "fixture must include a CostFact line"
        );
        assert!(
            !cost.issues().is_empty(),
            "fixture must include a CostFact issue"
        );
        let reported = ReportedCostEvidence::try_new(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            record.timing.completed_at,
        )
        .expect("reported-cost fixture");
        EvidenceEnvelopeV11::try_new_with_cost_evidence(
            record.request_id.clone(),
            record,
            Some(usage),
            Some(context),
            Some(cost),
            Some(reported),
            diagnostics,
            artifacts,
        )
        .expect("rated V11 fixture")
    }

    async fn metered_credit_envelope(
        database: &TestDatabase,
        record: RequestRecord,
    ) -> (EvidenceEnvelopeV11, CreditAccountSnapshot) {
        let base = rated_envelope_with_children(record, Vec::new(), Vec::new());
        let rating_context = base
            .rating_context()
            .expect("metered credit fixture rating context")
            .clone();
        let pricing_at = rating_context.pricing_at();
        let observed_at = pricing_at - 20;
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    101, 'credit-hash-101', 'cyde', 'last', 'credit-envelope',
                    'ALLOW', TRUE, 100, 100
                 );
                 INSERT INTO credit_account (
                    id, api_key_id, currency, status, revision, created_at, updated_at, closed_at
                 ) VALUES (901, 101, 'CNY', 'OPEN', 0, 100, 100, NULL);
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos, operation_id, reason,
                    request_record_id, replenishment_cycle_id, created_at
                 ) VALUES (902, 901, 'OPENING_GRANT', 100000, NULL, NULL, NULL, NULL, 100);
                 INSERT INTO credit_balance_projection (
                    credit_account_id, revision, available_amount_picos,
                    consumed_amount_picos, unknown_exposure_count,
                    last_transaction_id, updated_at
                 ) VALUES (901, 1, 100000, 0, 0, 902, 100);
                 INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES (
                    911, 'AUTOMATIC', 'ECB', '2023-11-14', {observed_at}, {observed_at},
                    {observed_at}, '2023-11-14', '{observation_fingerprint}', NULL, NULL,
                    {observed_at}
                 );
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    912, 911, 'USD', 'CNY', 7, 1, 'DIRECT', NULL, NULL,
                    '2023-11-14', {observed_at}, {observed_at}, '{fact_fingerprint}',
                    {observed_at}
                 );",
                observation_fingerprint = format!("{:064x}", 911),
                fact_fingerprint = format!("{:064x}", 912),
            ))
            .await;
        let account = CreditAccountRepository::load(database.runtime().as_ref(), 901)
            .await
            .expect("metered credit fixture account should load")
            .expect("metered credit fixture account should exist");
        let envelope = attach_metered_credit_context(base, &account, observed_at);
        (envelope, account)
    }

    fn attach_metered_credit_context(
        base: EvidenceEnvelopeV11,
        account: &CreditAccountSnapshot,
        observed_at: i64,
    ) -> EvidenceEnvelopeV11 {
        let rating_context = base
            .rating_context()
            .expect("metered credit fixture rating context")
            .clone();
        let pricing_at = rating_context.pricing_at();
        let billing_context = BillingContextSnapshot {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode: BillingMode::Metered,
            rating_context: Some(rating_context.clone()),
            fx: Some(BillingFxSnapshot {
                source_currency: CurrencyCode::parse("USD").unwrap(),
                account_currency: CurrencyCode::parse("CNY").unwrap(),
                ratio: FxRatio::try_new(7, 1).unwrap(),
                fact_id: 912,
                observation_id: 911,
                derivation: Some(FxRateDerivation::Direct),
                readiness_anchor_only: false,
                provider: FxRateProvider::Ecb,
                provider_date: "2023-11-14".to_string(),
                published_at: observed_at,
                fetched_at: observed_at,
                effective_at: observed_at,
                created_at: observed_at,
            }),
            credit: Some(CreditRuntimeSnapshot {
                facts: CreditRuntimeFacts::from_account(account),
                verified_at: pricing_at,
                in_flight_count: 1,
            }),
        };
        let envelope = EvidenceEnvelopeV11::try_new_with_billing_evidence(
            base.request_id().clone(),
            base.request_record().clone(),
            base.usage_fact().cloned(),
            Some(billing_context),
            Some(rating_context),
            base.initial_cost_fact().cloned(),
            base.reported_cost_evidence().cloned(),
            base.diagnostic_events().to_vec(),
            base.artifact_initial_manifests().to_vec(),
        )
        .expect("metered credit fixture should form a valid V11 envelope");
        envelope
    }

    fn model_free_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        let usage = usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenUncachedInput, 7)],
            UsageFinality::Final,
        );
        let cost = rate_model_free_cost_fact(&usage, RatingRequestOutcome::Succeeded)
            .expect("model-free CostFact fixture");
        let reported = ReportedCostEvidence::try_new(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            record.timing.completed_at,
        )
        .expect("model-free reported-cost fixture");
        EvidenceEnvelopeV11::try_new_with_cost_evidence(
            record.request_id.clone(),
            record,
            Some(usage),
            None,
            Some(cost),
            Some(reported),
            Vec::new(),
            Vec::new(),
        )
        .expect("model-free V11 fixture")
    }

    async fn api_key_rollup_storage_facts(
        database: &TestDatabase,
        api_key_id: i64,
        occurred_at: i64,
    ) -> ApiKeyRollupStorageFacts {
        let daily = ApiKeyRollupDaily::list_by_bucket(
            database.runtime().as_ref(),
            api_key_id,
            day_bucket_start(occurred_at),
        )
        .await
        .expect("daily rollup should load");
        let monthly = ApiKeyRollupMonthly::list_by_bucket(
            database.runtime().as_ref(),
            api_key_id,
            month_bucket_start(occurred_at),
        )
        .await
        .expect("monthly rollup should load");
        let daily = daily.first();
        let monthly = monthly.first();
        ApiKeyRollupStorageFacts {
            daily_request_count: daily.map_or(0, |row| row.request_count),
            daily_known_token_lower_bound: daily.map_or(0, |row| row.known_token_lower_bound),
            daily_token_usage_gap_count: daily.map_or(0, |row| row.token_usage_gap_count),
            monthly_request_count: monthly.map_or(0, |row| row.request_count),
            monthly_known_token_lower_bound: monthly.map_or(0, |row| row.known_token_lower_bound),
            monthly_token_usage_gap_count: monthly.map_or(0, |row| row.token_usage_gap_count),
        }
    }

    fn artifact_manifests(request_id: &RequestRecordId) -> Vec<ArtifactInitialManifestV4> {
        let downstream = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 11,
            stored_size_bytes: 31,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: crate::service::artifact::ArtifactStorageBackendV4::Local,
            object_key: ArtifactObjectKeyV1::for_request(
                request_id,
                ArtifactKindV4::DownstreamRequest,
            ),
            captured_at: 1_700_000_000_030,
        })
        .expect("complete Artifact fixture should be valid");
        let upstream = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            failure_code: ArtifactFailureCodeV4::BodyReadFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Other,
            original_size_bytes: None,
            captured_at: 1_700_000_000_040,
        })
        .expect("failed Artifact fixture should be valid");
        vec![downstream, upstream]
    }

    fn four_artifact_manifests(request_id: &RequestRecordId) -> Vec<ArtifactInitialManifestV4> {
        let mut manifests = artifact_manifests(request_id);
        manifests.push(
            ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
                request_id: request_id.clone(),
                artifact_kind: ArtifactKindV4::UpstreamResponse,
                failure_code: ArtifactFailureCodeV4::BodyDecodeFailed,
                content_type: ArtifactContentTypeV4::Unknown,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: None,
                captured_at: 1_700_000_000_050,
            })
            .expect("failed upstream response Artifact fixture should be valid"),
        );
        manifests.push(
            ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                request_id: request_id.clone(),
                artifact_kind: ArtifactKindV4::DownstreamResponse,
                content_type: ArtifactContentTypeV4::Json,
                content_encoding: ArtifactContentEncodingV4::Identity,
                original_size_bytes: 13,
                stored_size_bytes: 33,
                content_sha256: "c".repeat(64),
                object_sha256: "d".repeat(64),
                storage_backend: crate::service::artifact::ArtifactStorageBackendV4::Local,
                object_key: ArtifactObjectKeyV1::for_request(
                    request_id,
                    ArtifactKindV4::DownstreamResponse,
                ),
                captured_at: 1_700_000_000_060,
            })
            .expect("complete downstream response Artifact fixture should be valid"),
        );
        manifests
    }

    fn full_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        full_diagnostic_envelope_with_target(record, &"诊断路径.".repeat(256))
    }

    fn full_rated_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        let diagnostics = DiagnosticCollectorV3::full_contract_for_test(
            record.request_id.clone(),
            &"诊断路径.".repeat(256),
        )
        .into_events();
        let artifacts = artifact_manifests(&record.request_id);
        rated_envelope_with_children(record, diagnostics, artifacts)
    }

    fn full_diagnostic_envelope_with_target(
        record: RequestRecord,
        target: &str,
    ) -> EvidenceEnvelopeV11 {
        let diagnostics =
            DiagnosticCollectorV3::full_contract_for_test(record.request_id.clone(), target)
                .into_events();
        assert_eq!(diagnostics.len(), MAX_DIAGNOSTIC_EVENTS_V3);
        let artifacts = artifact_manifests(&record.request_id);
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, diagnostics, artifacts)
            .expect("full diagnostic fixture should form a valid Envelope")
    }

    fn conflicting_diagnostic_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
        full_diagnostic_envelope_with_target(
            envelope.request_record().clone(),
            &"different-target.".repeat(128),
        )
    }

    fn conflicting_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
        let mut record = envelope.request_record().clone();
        record.client_ip = Some("192.0.2.44".to_string());
        EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record,
            envelope.diagnostic_events().to_vec(),
            envelope.artifact_initial_manifests().to_vec(),
        )
        .expect("conflicting test Envelope should remain valid")
    }

    fn conflicting_usage_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        observation
            .observe_meter(
                UsageMeter::ImageInputCount,
                1,
                UsageEvidenceSource::DerivedExact,
            )
            .expect("conflicting exact image count should be valid");
        let fact = UsageFact::freeze(observation, UsageFinality::NonFinal)
            .expect("conflicting UsageFact should freeze")
            .fact;
        EvidenceEnvelopeV11::try_new_with_usage_fact(
            envelope.request_id().clone(),
            envelope.request_record().clone(),
            Some(fact),
            envelope.diagnostic_events().to_vec(),
            envelope.artifact_initial_manifests().to_vec(),
        )
        .expect("Usage-only conflicting Envelope should remain valid")
    }

    async fn evidence_storage_facts(
        database: &TestDatabase,
        request_id: &str,
    ) -> EvidenceStorageFacts {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel::OptionalExtension;

                        let record_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let receipt_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let usage_fact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            usage_fact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_line_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact_line::table
                                .inner_join(cost_fact::table.inner_join(request_record::table))
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_issue_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact_issue::table
                                .inner_join(cost_fact::table.inner_join(request_record::table))
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let reported_cost_evidence_count =
                            diesel_async::RunQueryDsl::get_result::<i64>(
                                reported_cost_evidence::table
                                    .inner_join(request_record::table)
                                    .filter(request_record::dsl::request_id.eq(&request_id))
                                    .count(),
                                &mut **conn,
                            )
                            .await?;
                        let artifact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_artifact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let receipt_artifact_count = diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::artifact_count),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_schema_version = diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::schema_version),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_usage_fact_present = diesel_async::RunQueryDsl::first::<bool>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::usage_fact_present),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_cost_fact_present = diesel_async::RunQueryDsl::first::<bool>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::cost_fact_present),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_credit_settlement_present =
                            diesel_async::RunQueryDsl::first::<bool>(
                                request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&request_id),
                                    )
                                    .select(
                                        request_evidence_envelope_receipt::dsl::credit_settlement_present,
                                    ),
                                &mut **conn,
                            )
                            .await
                            .optional()?;
                        let receipt_credit_transaction_count =
                            diesel_async::RunQueryDsl::first::<i32>(
                                request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&request_id),
                                    )
                                    .select(
                                        request_evidence_envelope_receipt::dsl::credit_transaction_count,
                                    ),
                                &mut **conn,
                            )
                            .await
                            .optional()?;
                        let record_persisted_at = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::persisted_at),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_persisted_at = diesel_async::RunQueryDsl::first::<i64>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::persisted_at),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        Ok(EvidenceStorageFacts {
                            record_count,
                            usage_fact_count,
                            cost_fact_count,
                            cost_fact_line_count,
                            cost_fact_issue_count,
                            reported_cost_evidence_count,
                            receipt_count,
                            artifact_count,
                            receipt_schema_version,
                            receipt_artifact_count,
                            receipt_usage_fact_present,
                            receipt_cost_fact_present,
                            receipt_credit_settlement_present,
                            receipt_credit_transaction_count,
                            record_persisted_at,
                            receipt_persisted_at,
                        })
                    })
                })
            })
            .await
            .expect("evidence storage facts should query")
    }

    async fn diagnostic_storage_facts(
        database: &TestDatabase,
        request_id: &str,
    ) -> DiagnosticStorageFacts {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel::OptionalExtension;

                        macro_rules! count_for_request {
                            ($table:ident) => {
                                diesel_async::RunQueryDsl::get_result::<i64>(
                                    $table::table
                                        .inner_join(request_diagnostic_event::table)
                                        .filter(
                                            request_diagnostic_event::dsl::request_id
                                                .eq(&request_id),
                                        )
                                        .count(),
                                    &mut **conn,
                                )
                                .await?
                            };
                        }

                        let event_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_diagnostic_event::table
                                .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let source_count = count_for_request!(request_diagnostic_source);
                        let acl_count = count_for_request!(request_diagnostic_acl);
                        let governance_count = count_for_request!(request_diagnostic_governance);
                        let usage_count = count_for_request!(request_diagnostic_usage);
                        let provider_key_count =
                            count_for_request!(request_diagnostic_provider_key);
                        let patch_evaluation_count =
                            count_for_request!(request_diagnostic_patch_evaluation);
                        let patch_layer_count = count_for_request!(request_diagnostic_patch_layer);
                        let patch_rule_count = count_for_request!(request_diagnostic_patch_rule);
                        let patch_conflict_count =
                            count_for_request!(request_diagnostic_patch_conflict);
                        let transform_segment_count =
                            count_for_request!(request_diagnostic_transform_segment);
                        let transform_issue_count =
                            count_for_request!(request_diagnostic_transform_issue);
                        let truncation_count = count_for_request!(request_diagnostic_truncation);
                        let detail_count = source_count
                            + acl_count
                            + governance_count
                            + usage_count
                            + provider_key_count
                            + patch_evaluation_count
                            + patch_layer_count
                            + patch_rule_count
                            + patch_conflict_count
                            + transform_segment_count
                            + transform_issue_count
                            + truncation_count;
                        let receipt_event_count = diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(
                                    request_evidence_envelope_receipt::dsl::diagnostic_event_count,
                                ),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let minimum_sequence = diesel_async::RunQueryDsl::first::<Option<i32>>(
                            request_diagnostic_event::table
                                .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                                .select(diesel::dsl::min(request_diagnostic_event::dsl::sequence)),
                            &mut **conn,
                        )
                        .await?;
                        let maximum_sequence = diesel_async::RunQueryDsl::first::<Option<i32>>(
                            request_diagnostic_event::table
                                .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                                .select(diesel::dsl::max(request_diagnostic_event::dsl::sequence)),
                            &mut **conn,
                        )
                        .await?;
                        Ok(DiagnosticStorageFacts {
                            event_count,
                            detail_count,
                            source_count,
                            acl_count,
                            governance_count,
                            usage_count,
                            provider_key_count,
                            patch_evaluation_count,
                            patch_layer_count,
                            patch_rule_count,
                            patch_conflict_count,
                            transform_segment_count,
                            transform_issue_count,
                            truncation_count,
                            receipt_event_count,
                            minimum_sequence,
                            maximum_sequence,
                        })
                    })
                })
            })
            .await
            .expect("diagnostic storage facts should query")
    }

    fn full_diagnostic_storage_facts() -> DiagnosticStorageFacts {
        DiagnosticStorageFacts {
            event_count: 128,
            detail_count: 128,
            source_count: 1,
            acl_count: 1,
            governance_count: 1,
            usage_count: 6,
            provider_key_count: 1,
            patch_evaluation_count: 1,
            patch_layer_count: 4,
            patch_rule_count: 43,
            patch_conflict_count: 1,
            transform_segment_count: 2,
            transform_issue_count: 66,
            truncation_count: 1,
            receipt_event_count: Some(128),
            minimum_sequence: Some(1),
            maximum_sequence: Some(128),
        }
    }

    fn empty_diagnostic_storage_facts() -> DiagnosticStorageFacts {
        DiagnosticStorageFacts {
            event_count: 0,
            detail_count: 0,
            source_count: 0,
            acl_count: 0,
            governance_count: 0,
            usage_count: 0,
            provider_key_count: 0,
            patch_evaluation_count: 0,
            patch_layer_count: 0,
            patch_rule_count: 0,
            patch_conflict_count: 0,
            transform_segment_count: 0,
            transform_issue_count: 0,
            truncation_count: 0,
            receipt_event_count: None,
            minimum_sequence: None,
            maximum_sequence: None,
        }
    }

    async fn assert_artifact_lifecycle_repository_contract(
        database: &TestDatabase,
        request_id_value: &str,
    ) {
        let runtime = database.runtime();
        let envelope = full_diagnostic_envelope(models_list_record_fixture(
            request_id_value,
            1_700_000_000_000,
        ));
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("Artifact lifecycle fixture should persist");
        let request_id = RequestRecordId::parse(request_id_value).unwrap();
        let initial = RequestRecordRepository::get_artifact_by_request_and_kind(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(initial.object_state, ArtifactObjectStateV4::Present);
        assert_eq!(initial.last_verified_at, None);
        assert!(
            RequestRecordRepository::final_artifact_reference_exists(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
            )
            .await
            .unwrap()
        );
        assert!(
            !RequestRecordRepository::final_artifact_reference_exists(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::UpstreamRequest,
            )
            .await
            .unwrap()
        );

        let batch = RequestRecordRepository::list_present_artifacts(runtime.as_ref(), None, 1)
            .await
            .unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].request_id, request_id);
        let cursor = ArtifactLifecycleCursor {
            request_record_id: batch[0].artifact.request_record_id,
            artifact_kind: batch[0].artifact.initial_manifest.artifact_kind(),
        };
        assert!(
            RequestRecordRepository::list_present_artifacts(runtime.as_ref(), Some(cursor), 1)
                .await
                .unwrap()
                .is_empty()
        );

        assert!(
            RequestRecordRepository::transition_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Present,
                ArtifactObjectStateV4::Missing,
                1_700_000_000_100,
            )
            .await
            .unwrap()
        );
        assert!(
            !RequestRecordRepository::transition_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Present,
                ArtifactObjectStateV4::Corrupt,
                1_700_000_000_101,
            )
            .await
            .unwrap(),
            "stale expected state must not overwrite a newer lifecycle state"
        );
        assert!(
            RequestRecordRepository::verify_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Missing,
                1_700_000_000_200,
            )
            .await
            .unwrap()
        );
        assert!(
            RequestRecordRepository::verify_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Present,
                1_700_000_000_300,
            )
            .await
            .unwrap()
        );
        assert!(
            !RequestRecordRepository::verify_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Present,
                1_700_000_000_250,
            )
            .await
            .unwrap(),
            "an older concurrent verification must become a no-op"
        );
        let verified = RequestRecordRepository::get_artifact_by_request_and_kind(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(verified.object_state, ArtifactObjectStateV4::Present);
        assert_eq!(verified.object_state_updated_at, 1_700_000_000_200);
        assert_eq!(verified.last_verified_at, Some(1_700_000_000_300));
        assert_eq!(verified.initial_manifest, initial.initial_manifest);

        assert!(
            RequestRecordRepository::transition_artifact_state(
                runtime.as_ref(),
                &request_id,
                ArtifactKindV4::DownstreamRequest,
                ArtifactObjectStateV4::Present,
                ArtifactObjectStateV4::Corrupt,
                1_700_000_000_400,
            )
            .await
            .unwrap()
        );
        let corrupt = RequestRecordRepository::get_artifact_by_request_and_kind(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(corrupt.object_state, ArtifactObjectStateV4::Corrupt);
        assert_eq!(corrupt.initial_manifest, initial.initial_manifest);
    }

    #[tokio::test]
    async fn sqlite_artifact_lifecycle_repository_is_typed_monotonic_and_cursor_bounded() {
        let database =
            TestDatabase::new_sqlite_default("artifact-lifecycle-repository.sqlite").await;
        assert_artifact_lifecycle_repository_contract(
            &database,
            "0f1cc9e5-12f7-45eb-a020-71a0b742fef0",
        )
        .await;
    }

    #[tokio::test]
    async fn sqlite_artifact_backend_guard_rejects_only_a_different_selected_backend() {
        let database = TestDatabase::new_sqlite_default("artifact-backend-guard.sqlite").await;
        let runtime = database.runtime();
        let envelope = full_diagnostic_envelope(models_list_record_fixture(
            "1f1cc9e5-12f7-45eb-a020-71a0b742fef1",
            1_700_000_000_000,
        ));
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap();

        assert!(
            !RequestRecordRepository::artifact_backend_mismatch_exists(
                runtime.as_ref(),
                ArtifactStorageBackendV4::Local,
            )
            .await
            .unwrap()
        );
        assert!(
            RequestRecordRepository::artifact_backend_mismatch_exists(
                runtime.as_ref(),
                ArtifactStorageBackendV4::S3,
            )
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    #[ignore = "requires the dedicated R4.6 PostgreSQL 17 database"]
    async fn postgres_artifact_lifecycle_repository_matches_sqlite_contract() {
        const DATABASE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
        let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
            panic!("{DATABASE_URL_ENV} must point to the dedicated R4.6 PostgreSQL 17 database")
        });
        TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE_NAME, "postgres");
        let database = TestDatabase::new_postgres(&database_url).await;
        assert_artifact_lifecycle_repository_contract(
            &database,
            "0f1cc9e5-12f7-45eb-a020-71a0b742fef0",
        )
        .await;
    }

    fn assert_insert_and_idempotent(outcomes: &[PersistOutcome], expected_id: i64) {
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.contains(&PersistOutcome::Inserted {
            request_record_id: expected_id,
            credit_account: None,
        }));
        assert!(outcomes.contains(&PersistOutcome::AlreadyPersisted {
            request_record_id: expected_id,
        }));
    }

    #[test]
    fn persistence_classifier_is_narrow_and_never_exposes_database_text() {
        use diesel::result::{DatabaseErrorKind, Error};

        let busy = classify_diesel_error(
            Error::DatabaseError(
                DatabaseErrorKind::Unknown,
                Box::new("database is locked".to_string()),
            ),
            DatabaseBackendKind::Sqlite,
        );
        assert_eq!(
            busy,
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SqliteBusy,
            }
        );
        let lookalike = classify_diesel_error(
            Error::DatabaseError(
                DatabaseErrorKind::Unknown,
                Box::new("secret=never-log; arbitrary locked row".to_string()),
            ),
            DatabaseBackendKind::Sqlite,
        );
        assert_eq!(
            lookalike,
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::UnknownSafe,
            }
        );
        assert_eq!(lookalike.category().as_str(), "unknown_safe");
        assert!(!lookalike.is_transient());

        let postgres_disconnect = classify_diesel_error(
            Error::DatabaseError(
                DatabaseErrorKind::ClosedConnection,
                Box::new("secret=never-log; connection closed".to_string()),
            ),
            DatabaseBackendKind::Postgres,
        );
        assert_eq!(
            postgres_disconnect,
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Connection,
            }
        );
        let postgres_serialization = classify_diesel_error(
            Error::DatabaseError(
                DatabaseErrorKind::SerializationFailure,
                Box::new("secret=never-log; serialization".to_string()),
            ),
            DatabaseBackendKind::Postgres,
        );
        assert_eq!(
            postgres_serialization,
            EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::SerializationFailure,
            }
        );
        assert_eq!(postgres_disconnect.category().as_str(), "connection");
        assert_eq!(
            postgres_serialization.category().as_str(),
            "serialization_failure"
        );

        assert_eq!(
            EvidencePersistenceError::from(PersistenceError::ShuttingDown),
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Shutdown,
            }
        );
        assert_eq!(
            EvidencePersistenceError::from(PersistenceError::NestedOperation),
            EvidencePersistenceError::Permanent {
                category: EvidenceErrorCategory::Invariant,
            }
        );
    }

    #[test]
    fn receipt_v11_identity_includes_fact_diagnostic_and_artifact_counts() {
        let receipt = RequestEvidenceEnvelopeReceiptRow {
            request_id: "001cc9e5-12f7-45eb-a020-71a0b742fef0".to_string(),
            request_record_id: 7,
            schema_version: 9,
            content_sha256: "digest".to_string(),
            diagnostic_event_count: 128,
            artifact_count: 4,
            usage_fact_present: false,
            cost_fact_present: true,
            credit_settlement_present: false,
            credit_transaction_count: 0,
            persisted_at: 1,
        };
        assert!(receipt.cost_fact_present);
        assert!(!receipt.credit_settlement_present);
        assert_eq!(receipt.credit_transaction_count, 0);
        assert_eq!(
            outcome_for_receipt(&receipt, 9, "digest", 128, 4, false, true, false, 0),
            PersistOutcome::AlreadyPersisted {
                request_record_id: 7,
            }
        );
        assert_eq!(
            outcome_for_receipt(&receipt, 9, "digest", 128, 3, false, true, false, 0),
            PersistOutcome::Conflict {
                existing_request_record_id: 7,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            outcome_for_receipt(&receipt, 9, "digest", 128, 4, true, true, false, 0),
            PersistOutcome::Conflict {
                existing_request_record_id: 7,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
    }

    #[tokio::test]
    async fn sqlite_diagnostics_query_reconstructs_the_bounded_ordered_typed_union() {
        let database =
            TestDatabase::new_sqlite_default("diagnostics-query-reconstruct.sqlite").await;
        let request_id = "0b1cc9e5-12f7-45eb-a020-71a0b742fef0";
        let full_envelope = full_diagnostic_envelope(success_record(request_id, 1_700_000_000_900));
        RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &full_envelope)
            .await
            .expect("typed diagnostics fixture should persist");

        let timeline = RequestRecordRepository::get_diagnostics_by_request_id(
            database.runtime().as_ref(),
            request_id,
        )
        .await
        .expect("typed diagnostics should reconstruct");
        assert_eq!(timeline.request_id, request_id);
        assert_eq!(
            timeline.record_context,
            RequestDiagnosticRecordContext {
                downstream_protocol: DownstreamProtocol::Openai,
                actual_response_mode: ActualResponseMode::NonStreaming,
                upstream_protocol: Some(UpstreamProtocol::Openai),
                upstream_http_status: Some(200),
                terminal_stage: ExecutionStage::DownstreamSend,
            }
        );
        assert_eq!(timeline.events.len(), MAX_DIAGNOSTIC_EVENTS_V3);
        assert!(timeline.has_truncation);
        for (index, (event, domain_event)) in timeline
            .events
            .iter()
            .zip(full_envelope.diagnostic_events())
            .enumerate()
        {
            assert_eq!(usize::from(event.sequence), index + 1);
            assert_eq!(event.event_schema_version, 3);
            assert_eq!(event.scope, event.detail.scope());
            assert_eq!(event.sequence, domain_event.sequence());
            assert_eq!(event.scope, domain_event.scope());
            assert_eq!(event.stage, domain_event.stage());
            assert_eq!(event.occurred_after_ms, domain_event.occurred_after_ms());
            assert_eq!(event.summary, domain_event.summary().value());
            assert_eq!(event.detail, *domain_event.detail());
        }
        assert_eq!(
            timeline.events.last().unwrap().detail.kind().as_str(),
            "COLLECTION_TRUNCATED"
        );

        let empty_request_id = "0c1cc9e5-12f7-45eb-a020-71a0b742fef0";
        RequestRecordRepository::persist_envelope(
            database.runtime().as_ref(),
            &envelope(models_list_record_fixture(
                empty_request_id,
                1_700_000_000_901,
            )),
        )
        .await
        .expect("empty diagnostics fixture should persist");
        let empty = RequestRecordRepository::get_diagnostics_by_request_id(
            database.runtime().as_ref(),
            empty_request_id,
        )
        .await
        .expect("empty diagnostics should reconstruct");
        assert!(empty.events.is_empty());
        assert_eq!(
            empty.record_context.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(empty.record_context.upstream_protocol, None);
        assert_eq!(empty.record_context.upstream_http_status, None);
        assert!(!empty.has_truncation);
    }

    #[tokio::test]
    async fn sqlite_persist_envelope_is_atomic_idempotent_and_first_writer_wins() {
        let database = TestDatabase::new_sqlite_default("evidence-persist-envelope.sqlite").await;
        let runtime = database.runtime();
        assert_eq!(runtime.backend(), DatabaseBackendKind::Sqlite);
        assert!(runtime.background_capacity() >= 1);

        let request_id = "0a1cc9e5-12f7-45eb-a020-71a0b742fef0";
        let received_at = 1_700_000_001_000;
        let first_envelope = full_diagnostic_envelope(success_record(request_id, received_at));
        let inserted = RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
            .await
            .expect("first Envelope should persist");
        let request_record_id = match inserted {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("first persistence returned {other:?}"),
        };
        let first_facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(first_facts.record_count, 1);
        assert_eq!(first_facts.usage_fact_count, 1);
        assert_eq!(first_facts.cost_fact_count, 1);
        assert_eq!(first_facts.reported_cost_evidence_count, 1);
        assert_eq!(first_facts.receipt_count, 1);
        assert_eq!(first_facts.artifact_count, 2);
        assert_eq!(first_facts.receipt_schema_version, Some(11));
        assert_eq!(first_facts.receipt_artifact_count, Some(2));
        assert_eq!(first_facts.receipt_usage_fact_present, Some(true));
        assert_eq!(
            crate::database::usage_fact::UsageFactRepository::load_for_request_record(
                runtime.as_ref(),
                request_record_id,
            )
            .await
            .expect("persisted UsageFact should load"),
            first_envelope.usage_fact().cloned(),
        );
        let persisted_artifacts =
            RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
                .await
                .expect("typed Artifact metadata should reconstruct");
        assert_eq!(persisted_artifacts.len(), 2);
        assert_eq!(
            persisted_artifacts
                .iter()
                .map(|artifact| artifact.initial_manifest.clone())
                .collect::<Vec<_>>(),
            first_envelope.artifact_initial_manifests(),
        );
        assert_eq!(
            persisted_artifacts
                .iter()
                .map(|artifact| artifact.object_state)
                .collect::<Vec<_>>(),
            vec![
                ArtifactObjectStateV4::Present,
                ArtifactObjectStateV4::NotCreated,
            ],
        );
        assert_eq!(
            first_facts.record_persisted_at,
            first_facts.receipt_persisted_at
        );
        let first_diagnostic_facts = diagnostic_storage_facts(&database, request_id).await;
        assert_eq!(first_diagnostic_facts, full_diagnostic_storage_facts());

        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
                .await
                .expect("exact Envelope should be idempotent"),
            PersistOutcome::AlreadyPersisted { request_record_id }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id).await,
            first_facts,
            "exact persistence must not rewrite receipt or Record"
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts,
            "exact persistence must not reinsert diagnostic rows"
        );

        let conflict = conflicting_envelope(&first_envelope);
        assert_ne!(conflict.content_sha256(), first_envelope.content_sha256());
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &conflict)
                .await
                .expect("conflicting Envelope is a typed outcome"),
            PersistOutcome::Conflict {
                existing_request_record_id: request_record_id,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id).await,
            first_facts,
            "conflict must preserve the first writer"
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts,
            "conflict must preserve the first diagnostic set"
        );
        let diagnostic_conflict = conflicting_diagnostic_envelope(&first_envelope);
        assert_ne!(
            diagnostic_conflict.content_sha256(),
            first_envelope.content_sha256()
        );
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &diagnostic_conflict)
                .await
                .expect("diagnostic-only digest difference is a typed conflict"),
            PersistOutcome::Conflict {
                existing_request_record_id: request_record_id,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts
        );
        let usage_conflict = conflicting_usage_envelope(&first_envelope);
        assert_ne!(
            usage_conflict.content_sha256(),
            first_envelope.content_sha256()
        );
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &usage_conflict)
                .await
                .expect("UsageFact-only digest difference is a typed conflict"),
            PersistOutcome::Conflict {
                existing_request_record_id: request_record_id,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id).await,
            first_facts
        );

        let legacy_id = "0b1cc9e5-12f7-45eb-a020-71a0b742fef1";
        let legacy_record = models_list_record_fixture(legacy_id, received_at + 1);
        let legacy = RequestRecordRepository::insert_record_without_receipt_for_test(
            runtime.as_ref(),
            &legacy_record,
        )
        .await
        .expect("Record-without-receipt fixture should insert");
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
                .await
                .expect("Record-without-receipt collision is a typed outcome"),
            PersistOutcome::Conflict {
                existing_request_record_id: legacy.record_id,
                conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
            }
        );
        let legacy_facts = evidence_storage_facts(&database, legacy_id).await;
        assert_eq!(legacy_facts.record_count, 1);
        assert_eq!(legacy_facts.usage_fact_count, 0);
        assert_eq!(legacy_facts.receipt_count, 0);
        assert_eq!(legacy_facts.artifact_count, 0);
        assert_eq!(legacy_facts.receipt_schema_version, None);
        assert_eq!(legacy_facts.receipt_artifact_count, None);
        assert_eq!(legacy_facts.receipt_usage_fact_present, None);
    }

    #[tokio::test]
    async fn sqlite_usage_fact_settlement_is_atomic_exactly_once_and_gap_explicit() {
        let database = TestDatabase::new_sqlite_default("usage-fact-settlement.sqlite").await;
        let runtime = database.runtime();
        let api_key_id = create_rollup_api_key(&database).await;
        let occurred_at = 1_744_000_000_000;

        let exact_record = record_for_api_key(
            "3a1cc9e5-12f7-45eb-a020-71a0b742fef0",
            occurred_at,
            api_key_id,
        );
        let exact = envelope_with_usage(
            exact_record,
            Some(usage_fact(
                UsageProducerProfile::OpenAiGeneration,
                &[
                    (UsageMeter::TokenUncachedInput, 12),
                    (UsageMeter::TokenCacheRead, 3),
                    (UsageMeter::TokenOutput, 5),
                ],
                UsageFinality::Final,
            )),
        );
        let exact_record_id =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &exact)
                .await
                .expect("complete UsageFact should settle")
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                other => panic!("complete UsageFact persistence returned {other:?}"),
            };

        let partial = envelope_with_usage(
            record_for_api_key(
                "3b1cc9e5-12f7-45eb-a020-71a0b742fef1",
                occurred_at + 1,
                api_key_id,
            ),
            Some(usage_fact(
                UsageProducerProfile::OpenAiGeneration,
                &[(UsageMeter::TokenUncachedInput, 7)],
                UsageFinality::NonFinal,
            )),
        );
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &partial)
            .await
            .expect("partial UsageFact should settle its known subtotal");

        let mut models_record =
            models_list_record_fixture("3c1cc9e5-12f7-45eb-a020-71a0b742fef2", occurred_at + 2);
        models_record.api_key.id = api_key_id;
        let models = envelope_with_usage(models_record, None);
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &models)
            .await
            .expect("non-dispatched ModelsList should settle as known zero without a gap");

        let mut count_tokens_record = record_for_api_key(
            "3d1cc9e5-12f7-45eb-a020-71a0b742fef3",
            occurred_at + 3,
            api_key_id,
        );
        count_tokens_record.operation = RequestOperation::CountTokens;
        let count_tokens_source = count_tokens_record
            .target
            .as_mut()
            .and_then(|target| target.source.as_mut())
            .expect("CountTokens fixture should retain its source");
        count_tokens_source.profile_type = UpstreamProfileType::Gemini;
        count_tokens_source.upstream_protocol = UpstreamProtocol::Gemini;
        let count_tokens = envelope_with_usage(
            count_tokens_record,
            Some(usage_fact(
                UsageProducerProfile::GeminiCountTokens,
                &[],
                UsageFinality::NonFinal,
            )),
        );
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &count_tokens)
            .await
            .expect("CountTokens should settle as natural known zero without a gap");

        let mut failed_record = record_for_api_key(
            "3e1cc9e5-12f7-45eb-a020-71a0b742fef4",
            occurred_at + 4,
            api_key_id,
        );
        failed_record.upstream_outcome = UpstreamOutcome::Failed;
        failed_record.downstream_http_status = Some(502);
        failed_record.outcome = TerminalOutcome::error(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::UpstreamServiceError,
                502,
                None,
                None,
                "upstream failed after reporting partial usage",
            )
            .expect("failed outcome facts should be valid"),
        )
        .expect("failed outcome should be valid");
        let failed = envelope_with_usage(
            failed_record,
            Some(usage_fact(
                UsageProducerProfile::OpenAiGeneration,
                &[(UsageMeter::TokenOutput, 3)],
                UsageFinality::NonFinal,
            )),
        );
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &failed)
            .await
            .expect("failed request should settle its known subtotal");

        let mut cancelled_record = record_for_api_key(
            "3f1cc9e5-12f7-45eb-a020-71a0b742fef5",
            occurred_at + 5,
            api_key_id,
        );
        cancelled_record.upstream_outcome = UpstreamOutcome::Indeterminate;
        cancelled_record.downstream_http_status = Some(499);
        cancelled_record.outcome = TerminalOutcome::cancelled(
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
            ErrorFacts::try_new(
                ProxyErrorCode::ClientCancelledError,
                499,
                None,
                None,
                "client cancelled after partial usage",
            )
            .expect("cancelled outcome facts should be valid"),
        )
        .expect("cancelled outcome should be valid");
        let cancelled = envelope_with_usage(
            cancelled_record,
            Some(usage_fact(
                UsageProducerProfile::OpenAiGeneration,
                &[(UsageMeter::TokenOutput, 4)],
                UsageFinality::NonFinal,
            )),
        );
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &cancelled)
            .await
            .expect("cancelled request should settle its known subtotal");

        let expected = ApiKeyRollupStorageFacts {
            daily_request_count: 6,
            daily_known_token_lower_bound: 34,
            daily_token_usage_gap_count: 3,
            monthly_request_count: 6,
            monthly_known_token_lower_bound: 34,
            monthly_token_usage_gap_count: 3,
        };
        assert_eq!(
            api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
            expected,
            "daily and monthly settlement must use canonical meters only"
        );

        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &exact)
                .await
                .expect("duplicate completion should resolve by immutable RequestRecord identity"),
            PersistOutcome::AlreadyPersisted {
                request_record_id: exact_record_id,
            }
        );
        assert_eq!(
            api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
            expected,
            "duplicate completion must not settle a second time"
        );
    }

    #[tokio::test]
    async fn sqlite_persist_envelope_writes_four_manifests_fact_and_v11_receipt_atomically() {
        let database =
            TestDatabase::new_sqlite_default("evidence-four-artifact-envelope.sqlite").await;
        let runtime = database.runtime();
        let request_id = "0d1cc9e5-12f7-45eb-a020-71a0b742fefd";
        let record = models_list_record_fixture(request_id, 1_700_000_001_500);
        let manifests = four_artifact_manifests(&record.request_id);
        let envelope = EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record,
            Vec::new(),
            manifests.clone(),
        )
        .expect("four-Artifact Envelope V11 should be valid");

        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("four-Artifact Envelope V11 should persist");
        let facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(facts.record_count, 1);
        assert_eq!(facts.usage_fact_count, 0);
        assert_eq!(facts.receipt_count, 1);
        assert_eq!(facts.artifact_count, 4);
        assert_eq!(facts.receipt_schema_version, Some(11));
        assert_eq!(facts.receipt_artifact_count, Some(4));
        assert_eq!(facts.receipt_usage_fact_present, Some(false));
        assert_eq!(facts.receipt_cost_fact_present, Some(false));
        assert_eq!(facts.receipt_credit_settlement_present, Some(false));
        assert_eq!(facts.receipt_credit_transaction_count, Some(0));

        let persisted =
            RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
                .await
                .expect("four typed Artifact manifests should reconstruct");
        assert_eq!(persisted.len(), 4);
        for manifest in manifests {
            assert!(
                persisted
                    .iter()
                    .any(|artifact| artifact.initial_manifest == manifest)
            );
        }
    }

    #[tokio::test]
    async fn sqlite_v11_initial_cost_reported_and_receipt_are_atomic_and_restart_idempotent() {
        let database = TestDatabase::new_sqlite_default("evidence-v11-initial-cost.sqlite").await;
        let request_id = "0e1cc9e5-12f7-45eb-a020-71a0b742fefe";
        let envelope = rated_envelope_with_children(
            success_record(request_id, 1_700_000_001_700),
            Vec::new(),
            Vec::new(),
        );
        let runtime = database.runtime();
        let request_record_id =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("V11 initial aggregate should persist")
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                other => panic!("unexpected initial persistence outcome: {other:?}"),
            };
        let facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(facts.record_count, 1);
        assert_eq!(facts.usage_fact_count, 1);
        assert_eq!(facts.cost_fact_count, 1);
        assert!(facts.cost_fact_line_count > 0);
        assert!(facts.cost_fact_issue_count > 0);
        assert_eq!(facts.reported_cost_evidence_count, 1);
        assert_eq!(facts.receipt_count, 1);
        assert_eq!(facts.receipt_schema_version, Some(11));
        assert_eq!(facts.receipt_usage_fact_present, Some(true));
        assert_eq!(facts.receipt_cost_fact_present, Some(true));
        assert_eq!(facts.receipt_credit_settlement_present, Some(false));
        assert_eq!(facts.receipt_credit_transaction_count, Some(0));

        let persisted = CostFactRepository::load(runtime.as_ref(), request_record_id)
            .await
            .expect("CostFact should load")
            .expect("CostFact should exist");
        assert_eq!(persisted.fact, *envelope.initial_cost_fact().unwrap());
        assert_eq!(
            ReportedCostEvidenceRepository::load(runtime.as_ref(), request_record_id)
                .await
                .expect("reported evidence should load")
                .unwrap()
                .evidence,
            *envelope.reported_cost_evidence().unwrap(),
        );
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("same-runtime duplicate should resolve"),
            PersistOutcome::AlreadyPersisted { request_record_id },
        );

        let restarted = DatabaseRuntime::connect(
            database.database_url(),
            1,
            crate::config::DatabaseIoConfig::default(),
        )
        .await
        .expect("restarted SQLite runtime should connect");
        assert_eq!(
            RequestRecordRepository::persist_envelope(&restarted, &envelope)
                .await
                .expect("post-restart duplicate should resolve from the V11 receipt"),
            PersistOutcome::AlreadyPersisted { request_record_id },
        );
        assert_eq!(
            CostFactRepository::load(&restarted, request_record_id)
                .await
                .expect("post-restart CostFact should load")
                .is_some(),
            true,
            "duplicate persistence must retain exactly one CostFact",
        );
    }

    #[tokio::test]
    async fn sqlite_v11_metered_credit_settlement_debits_and_projects_exactly_once() {
        let database =
            TestDatabase::new_sqlite_default("evidence-v11-credit-settlement.sqlite").await;
        let request_id = "111cc9e5-12f7-45eb-a020-71a0b742fe11";
        let (envelope, before) =
            metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_000)).await;
        let settlement_draft = envelope.credit_settlement().unwrap().clone();
        let transaction_draft = *envelope.credit_transaction().unwrap();
        let mutation = *envelope.credit_balance_projection().unwrap();
        let runtime = database.runtime();
        let (request_record_id, committed) =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("metered V11 aggregate should persist")
            {
                PersistOutcome::Inserted {
                    request_record_id,
                    credit_account: Some(account),
                } => (request_record_id, account),
                other => panic!("unexpected metered persistence outcome: {other:?}"),
            };

        assert_eq!(committed.id, before.id);
        assert_eq!(
            committed.projection.revision,
            before.projection.revision + 1
        );
        assert_eq!(
            committed.projection.available_amount_picos,
            before.projection.available_amount_picos + mutation.available_amount_delta_picos,
        );
        assert_eq!(
            committed.projection.consumed_amount_picos,
            before.projection.consumed_amount_picos + mutation.consumed_amount_delta_picos,
        );
        assert_eq!(
            committed.projection.unknown_exposure_count,
            before.projection.unknown_exposure_count + mutation.unknown_exposure_delta,
        );
        assert!(committed.projection.last_transaction_id.is_some());

        let settlement = CreditAccountRepository::load_settlement_by_request(
            runtime.as_ref(),
            request_record_id,
        )
        .await
        .expect("CreditSettlement should load")
        .expect("CreditSettlement should exist");
        assert_eq!(settlement.credit_account_id, before.id);
        assert_eq!(settlement.fx_rate_fact_id, settlement_draft.fx_rate_fact_id);
        assert_eq!(settlement.status, settlement_draft.status);
        assert_eq!(
            settlement.source_amount_picos,
            settlement_draft.source_amount_picos
        );
        assert_eq!(
            settlement.converted_amount_picos,
            settlement_draft.converted_amount_picos,
        );
        assert_eq!(
            settlement.unknown_exposure_delta,
            settlement_draft.unknown_exposure_delta,
        );
        let transactions =
            CreditAccountRepository::list_transactions(runtime.as_ref(), before.id, None, 10)
                .await
                .expect("CreditTransactions should list");
        assert_eq!(transactions.items.len(), 2, "opening grant plus one debit");
        assert_eq!(transactions.items[0].kind, CreditTransactionKind::CostDebit);
        assert_eq!(
            transactions.items[0].amount_picos,
            transaction_draft.amount_picos
        );
        assert_eq!(
            transactions.items[0].request_record_id,
            Some(request_record_id)
        );
        assert_eq!(
            RequestRecordRepository::load_request_ids_by_record_ids(
                runtime.as_ref(),
                &[request_record_id],
            )
            .await
            .expect("request IDs for credit transactions should load")
            .get(&request_record_id)
            .map(String::as_str),
            Some(request_id),
        );
        let facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(facts.receipt_credit_settlement_present, Some(true));
        assert_eq!(facts.receipt_credit_transaction_count, Some(1));
        assert!(
            CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
                .await
                .expect("credit projection should audit")
                .consistent
        );

        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("duplicate metered V11 aggregate should resolve"),
            PersistOutcome::AlreadyPersisted { request_record_id },
        );
        assert_eq!(
            CreditAccountRepository::load(runtime.as_ref(), before.id)
                .await
                .unwrap()
                .unwrap(),
            committed,
            "duplicate persistence must not project twice",
        );
        assert_eq!(
            CreditAccountRepository::list_transactions(runtime.as_ref(), before.id, None, 10)
                .await
                .unwrap()
                .items
                .len(),
            2,
            "duplicate persistence must not create a second debit",
        );
    }

    #[tokio::test]
    async fn admitted_metered_terminal_settles_after_its_api_key_is_deleted() {
        let database = TestDatabase::new_sqlite_default(
            "evidence-v11-credit-api-key-delete-settlement.sqlite",
        )
        .await;
        let request_id = "161cc9e5-12f7-45eb-a020-71a0b742fe16";
        let (envelope, before) =
            metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_025)).await;
        let runtime = database.runtime();

        ApiKey::delete(runtime.as_ref(), before.api_key_id)
            .await
            .expect("API key delete should close the admitted request's account");
        let closed = CreditAccountRepository::load(runtime.as_ref(), before.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed.status, CreditAccountStatus::Closed);
        assert_eq!(closed.revision, before.revision + 1);

        let committed = RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("already-admitted terminal evidence must survive API key deletion");
        let request_record_id = match committed {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: Some(account),
            } => {
                assert_eq!(account.status, CreditAccountStatus::Closed);
                request_record_id
            }
            other => panic!("unexpected deleted-key persistence outcome: {other:?}"),
        };
        assert!(
            CreditAccountRepository::load_settlement_by_request(
                runtime.as_ref(),
                request_record_id,
            )
            .await
            .unwrap()
            .is_some()
        );
        let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .unwrap();
        assert!(audit.consistent);
        assert_eq!(audit.transaction_count, 2);
        assert_eq!(audit.settlement_count, 1);
    }

    #[tokio::test]
    async fn sqlite_v11_metered_credit_precommit_transient_retry_commits_exactly_once() {
        let database =
            TestDatabase::new_sqlite_default("evidence-v11-credit-precommit-retry.sqlite").await;
        let request_id = "151cc9e5-12f7-45eb-a020-71a0b742fe15";
        let (envelope, before) =
            metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_050)).await;
        let runtime = database.runtime();

        assert_eq!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                PersistEnvelopeFailpoint::BeforeTransactionTransient,
            )
            .await,
            Err(EvidencePersistenceError::Transient {
                category: EvidenceErrorCategory::Execution,
            }),
        );
        let failed_facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(failed_facts.record_count, 0);
        assert_eq!(failed_facts.cost_fact_count, 0);
        assert_eq!(failed_facts.receipt_count, 0);
        assert_eq!(
            CreditAccountRepository::load(runtime.as_ref(), before.id)
                .await
                .unwrap()
                .unwrap(),
            before,
        );
        let failed_audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .unwrap();
        assert!(failed_audit.consistent);
        assert_eq!(failed_audit.transaction_count, 1);
        assert_eq!(failed_audit.settlement_count, 0);

        let (request_record_id, committed) =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("retry after a pre-commit transient failure should persist")
            {
                PersistOutcome::Inserted {
                    request_record_id,
                    credit_account: Some(account),
                } => (request_record_id, account),
                other => panic!("unexpected retry persistence outcome: {other:?}"),
            };
        let committed_facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(committed_facts.record_count, 1);
        assert_eq!(committed_facts.cost_fact_count, 1);
        assert_eq!(committed_facts.receipt_count, 1);
        assert_eq!(
            committed_facts.receipt_credit_settlement_present,
            Some(true)
        );
        assert_eq!(committed_facts.receipt_credit_transaction_count, Some(1));
        assert_eq!(
            committed.projection.revision,
            before.projection.revision + 1
        );
        let committed_audit =
            CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
                .await
                .unwrap();
        assert!(committed_audit.consistent);
        assert_eq!(committed_audit.transaction_count, 2);
        assert_eq!(committed_audit.settlement_count, 1);

        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("post-retry duplicate should resolve from the receipt"),
            PersistOutcome::AlreadyPersisted { request_record_id },
        );
        assert_eq!(
            CreditAccountRepository::load(runtime.as_ref(), before.id)
                .await
                .unwrap()
                .unwrap(),
            committed,
        );
        let duplicate_audit =
            CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
                .await
                .unwrap();
        assert!(duplicate_audit.consistent);
        assert_eq!(duplicate_audit.transaction_count, 2);
        assert_eq!(duplicate_audit.settlement_count, 1);
    }

    #[tokio::test]
    async fn sqlite_v11_metered_credit_failpoints_roll_back_the_whole_evidence_transaction() {
        for (index, failpoint) in [
            PersistEnvelopeFailpoint::AfterCreditTransactionInsert,
            PersistEnvelopeFailpoint::AfterCreditSettlementInsert,
            PersistEnvelopeFailpoint::AfterCreditProjectionUpdate,
        ]
        .into_iter()
        .enumerate()
        {
            let database = TestDatabase::new_sqlite_default(&format!(
                "evidence-v11-credit-failpoint-{index}.sqlite"
            ))
            .await;
            let request_id = format!("121cc9e5-12f7-45eb-a020-{index:012x}");
            let (envelope, before) = metered_credit_envelope(
                &database,
                success_record(&request_id, 1_700_000_002_100 + index as i64 * 100),
            )
            .await;
            let runtime = database.runtime();
            assert_eq!(
                RequestRecordRepository::persist_envelope_with_failpoint(
                    runtime.as_ref(),
                    &envelope,
                    failpoint,
                )
                .await,
                Err(EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Invariant,
                }),
            );
            assert_eq!(
                evidence_storage_facts(&database, &request_id)
                    .await
                    .record_count,
                0
            );
            assert_eq!(
                CreditAccountRepository::load(runtime.as_ref(), before.id)
                    .await
                    .unwrap()
                    .unwrap(),
                before,
            );
            let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
                .await
                .unwrap();
            assert!(audit.consistent);
            assert_eq!(audit.transaction_count, 1);
            assert_eq!(audit.settlement_count, 0);
        }
    }

    #[tokio::test]
    async fn sqlite_v11_concurrent_duplicate_metered_envelopes_create_one_debit() {
        async fn persist_with_retry(
            runtime: &DatabaseRuntime,
            envelope: &EvidenceEnvelopeV11,
        ) -> PersistOutcome {
            for attempt in 0..20 {
                match RequestRecordRepository::persist_envelope(runtime, envelope).await {
                    Ok(outcome) => return outcome,
                    Err(error) if error.is_transient() && attempt < 19 => {
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                    }
                    Err(error) => panic!("concurrent persistence did not recover: {error:?}"),
                }
            }
            unreachable!("bounded retry loop must return")
        }

        let database = TestDatabase::new_sqlite(
            "evidence-v11-credit-concurrent.sqlite",
            4,
            crate::config::DatabaseIoConfig::default(),
        )
        .await;
        let request_id = "131cc9e5-12f7-45eb-a020-71a0b742fe13";
        let (envelope, before) =
            metered_credit_envelope(&database, success_record(request_id, 1_700_000_002_500)).await;
        let runtime = database.runtime();
        let (left, right) = tokio::join!(
            persist_with_retry(runtime.as_ref(), &envelope),
            persist_with_retry(runtime.as_ref(), &envelope),
        );
        let outcomes = [left, right];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
                .count(),
            1,
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, PersistOutcome::AlreadyPersisted { .. }))
                .count(),
            1,
        );
        let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .unwrap();
        assert!(audit.consistent);
        assert_eq!(audit.transaction_count, 2, "opening grant plus one debit");
        assert_eq!(audit.settlement_count, 1);
    }

    #[tokio::test]
    async fn sqlite_v11_one_hundred_concurrent_metered_terminals_preserve_every_debit() {
        async fn persist_with_retry(
            runtime: &DatabaseRuntime,
            envelope: EvidenceEnvelopeV11,
        ) -> PersistOutcome {
            for attempt in 0..20 {
                match RequestRecordRepository::persist_envelope(runtime, &envelope).await {
                    Ok(outcome) => return outcome,
                    Err(error) if error.is_transient() && attempt < 19 => {
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                    }
                    Err(error) => panic!("concurrent persistence did not recover: {error:?}"),
                }
            }
            unreachable!("bounded retry loop must return")
        }

        const TERMINAL_COUNT: usize = 100;
        const RECEIVED_AT: i64 = 1_700_000_003_000;
        let started = std::time::Instant::now();
        let database = TestDatabase::new_sqlite(
            "evidence-v11-credit-100-concurrent.sqlite",
            1,
            crate::config::DatabaseIoConfig::default(),
        )
        .await;
        let first_request_id = "76000000-0000-4000-8000-000000000000";
        let (first, before) =
            metered_credit_envelope(&database, success_record(first_request_id, RECEIVED_AT)).await;
        let mutation = *first
            .credit_balance_projection()
            .expect("metered terminal must mutate the projection");
        let cost = first
            .initial_cost_fact()
            .expect("metered terminal must carry a CostFact");
        // Normal SQLite METERED persistence executes 19 fixed statements plus one
        // insert per CostFact line/issue. Transaction-control statements are not
        // counted, matching the repository query-count constants.
        let statements_per_terminal = 19 + cost.lines().len() + cost.issues().len();
        let observed_at = RECEIVED_AT - 10;
        let mut envelopes = Vec::with_capacity(TERMINAL_COUNT);
        envelopes.push(first);
        for ordinal in 1..TERMINAL_COUNT {
            let request_id = format!("76000000-0000-4000-8000-{ordinal:012}");
            let base = rated_envelope_with_children(
                success_record(&request_id, RECEIVED_AT + ordinal as i64),
                Vec::new(),
                Vec::new(),
            );
            envelopes.push(attach_metered_credit_context(base, &before, observed_at));
        }

        let runtime = database.runtime();
        let persistence_window = Arc::new(tokio::sync::Semaphore::new(8));
        let tasks = envelopes.into_iter().map(|envelope| {
            let runtime = Arc::clone(&runtime);
            let persistence_window = Arc::clone(&persistence_window);
            tokio::spawn(async move {
                let _permit = persistence_window
                    .acquire_owned()
                    .await
                    .expect("bounded persistence window should remain open");
                persist_with_retry(runtime.as_ref(), envelope).await
            })
        });
        let outcomes = join_all(tasks).await;
        assert_eq!(outcomes.len(), TERMINAL_COUNT);
        assert!(outcomes.into_iter().all(|result| matches!(
            result.expect("metered persistence task should join"),
            PersistOutcome::Inserted { .. }
        )));

        let audit = CreditAccountRepository::audit_projection(runtime.as_ref(), before.id)
            .await
            .expect("100-terminal projection should audit");
        assert!(audit.consistent);
        assert_eq!(audit.transaction_count, TERMINAL_COUNT + 1);
        assert_eq!(audit.settlement_count, TERMINAL_COUNT);
        assert_eq!(
            audit.stored.revision,
            before.projection.revision + TERMINAL_COUNT as i64
        );
        assert_eq!(
            audit.stored.available_amount_picos,
            before.projection.available_amount_picos
                + mutation.available_amount_delta_picos * TERMINAL_COUNT as i64
        );
        assert_eq!(
            audit.stored.consumed_amount_picos,
            before.projection.consumed_amount_picos
                + mutation.consumed_amount_delta_picos * TERMINAL_COUNT as i64
        );
        eprintln!(
            "R7.6 performance: fixture=100 concurrent METERED terminals; elapsed_ms={}; query_count={}; peak_rss_kib={}; transaction_count={}; settlement_count={}",
            started.elapsed().as_millis(),
            statements_per_terminal * TERMINAL_COUNT + CREDIT_PROJECTION_AUDIT_QUERY_COUNT,
            crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
            audit.transaction_count,
            audit.settlement_count,
        );
    }

    #[tokio::test]
    async fn sqlite_v11_model_free_cost_fact_is_atomic_without_credit_settlement() {
        let database = TestDatabase::new_sqlite_default("evidence-v11-model-free.sqlite").await;
        let request_id = "101cc9e5-12f7-45eb-a020-71a0b742fe10";
        let envelope = model_free_envelope(success_record(request_id, 1_700_000_001_900));
        let runtime = database.runtime();
        let request_record_id =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("FREE V11 aggregate should persist")
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                other => panic!("unexpected FREE persistence outcome: {other:?}"),
            };
        let facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(facts.record_count, 1);
        assert_eq!(facts.usage_fact_count, 1);
        assert_eq!(facts.cost_fact_count, 1);
        assert_eq!(facts.cost_fact_line_count, 0);
        assert_eq!(facts.cost_fact_issue_count, 0);
        assert_eq!(facts.reported_cost_evidence_count, 1);
        assert_eq!(facts.receipt_schema_version, Some(11));
        assert_eq!(facts.receipt_cost_fact_present, Some(true));
        assert_eq!(facts.receipt_credit_settlement_present, Some(false));
        assert_eq!(facts.receipt_credit_transaction_count, Some(0));
        let persisted = CostFactRepository::load(runtime.as_ref(), request_record_id)
            .await
            .expect("FREE CostFact should load")
            .expect("FREE CostFact should exist");
        assert_eq!(persisted.fact.billing_mode(), BillingMode::Free);
        assert_eq!(
            persisted.fact.non_billable_reason(),
            Some(CostNonBillableReason::ModelFree),
        );
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
                .await
                .expect("duplicate FREE envelope should resolve"),
            PersistOutcome::AlreadyPersisted { request_record_id },
        );
    }

    #[tokio::test]
    async fn sqlite_v11_resolution_failure_persists_queryable_rating_failed_fact() {
        let database = TestDatabase::new_sqlite_default("evidence-v11-rating-failed.sqlite").await;
        let record = success_record("0f1cc9e5-12f7-45eb-a020-71a0b742feff", 1_700_000_001_800);
        let usage = usage_fact(
            UsageProducerProfile::OpenAiGeneration,
            &[(UsageMeter::TokenUncachedInput, 7)],
            UsageFinality::NonFinal,
        );
        let target = record.target.as_ref().unwrap();
        let source = target.source.as_ref().unwrap();
        let context = RatingContextSnapshot::try_new(
            record
                .timing
                .received_at
                .saturating_add(record.timing.upstream_request_sent_after_ms.unwrap_or(0)),
            target.provider.id,
            target.model.id,
            source.id,
            Some(RateCardBindingSnapshot::try_new(target.model.id, 9, 901).unwrap()),
            None,
            None,
            RatingContextState::ResolutionFailed,
        )
        .unwrap();
        let cost = rate_cost_fact(RatingEngineInput {
            request_outcome: RatingRequestOutcome::Succeeded,
            usage: &usage,
            context: Some(&context),
        })
        .unwrap();
        assert_eq!(
            cost.status(),
            crate::cost::rating::RatingStatus::RatingFailed
        );
        let reported = ReportedCostEvidence::try_new(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            record.timing.completed_at,
        )
        .unwrap();
        let envelope = EvidenceEnvelopeV11::try_new_with_cost_evidence(
            record.request_id.clone(),
            record,
            Some(usage),
            Some(context),
            Some(cost),
            Some(reported),
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        let request_record_id =
            match RequestRecordRepository::persist_envelope(database.runtime().as_ref(), &envelope)
                .await
                .unwrap()
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                other => panic!("unexpected rating-failed persistence outcome: {other:?}"),
            };
        let persisted = CostFactRepository::load(database.runtime().as_ref(), request_record_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            persisted.fact.status(),
            crate::cost::rating::RatingStatus::RatingFailed
        );
        assert_eq!(
            persisted.fact.issues()[0].code,
            crate::cost::rating::RatingIssueCode::ContextResolutionFailed,
        );
    }

    #[tokio::test]
    async fn sqlite_transaction_failpoints_rollback_record_every_detail_and_receipt() {
        let database =
            TestDatabase::new_sqlite_default("evidence-transaction-rollback.sqlite").await;
        let runtime = database.runtime();
        let api_key_id = create_rollup_api_key(&database).await;

        for (index, failpoint) in [
            PersistEnvelopeFailpoint::AfterRequestRecordInsert,
            PersistEnvelopeFailpoint::AfterUsageFactInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
            PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
            PersistEnvelopeFailpoint::AfterApiKeyRollupInsert,
            PersistEnvelopeFailpoint::AfterDiagnosticEventInsert,
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Source),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Acl),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::Governance,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Usage),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::ProviderKey,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchEvaluation,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchLayer,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::PatchRule),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchConflict,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::TransformSegment,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::TransformIssue,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::Truncation,
            ),
            PersistEnvelopeFailpoint::AfterArtifactInsert,
            PersistEnvelopeFailpoint::AfterReceiptInsert,
        ]
        .into_iter()
        .enumerate()
        {
            let request_id = format!("1a1cc9e5-12f7-45eb-a020-{index:012x}");
            let occurred_at = 1_700_000_002_000 + index as i64;
            let envelope = full_rated_diagnostic_envelope(record_for_api_key(
                &request_id,
                occurred_at,
                api_key_id,
            ));
            assert_eq!(
                RequestRecordRepository::persist_envelope_with_failpoint(
                    runtime.as_ref(),
                    &envelope,
                    failpoint,
                )
                .await,
                Err(EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Invariant,
                })
            );
            assert_eq!(
                evidence_storage_facts(&database, &request_id).await,
                EvidenceStorageFacts {
                    record_count: 0,
                    usage_fact_count: 0,
                    cost_fact_count: 0,
                    cost_fact_line_count: 0,
                    cost_fact_issue_count: 0,
                    reported_cost_evidence_count: 0,
                    receipt_count: 0,
                    artifact_count: 0,
                    receipt_schema_version: None,
                    receipt_artifact_count: None,
                    receipt_usage_fact_present: None,
                    receipt_cost_fact_present: None,
                    receipt_credit_settlement_present: None,
                    receipt_credit_transaction_count: None,
                    record_persisted_at: None,
                    receipt_persisted_at: None,
                }
            );
            assert_eq!(
                diagnostic_storage_facts(&database, &request_id).await,
                empty_diagnostic_storage_facts()
            );
            assert_eq!(
                api_key_rollup_storage_facts(&database, api_key_id, occurred_at).await,
                ApiKeyRollupStorageFacts {
                    daily_request_count: 0,
                    daily_known_token_lower_bound: 0,
                    daily_token_usage_gap_count: 0,
                    monthly_request_count: 0,
                    monthly_known_token_lower_bound: 0,
                    monthly_token_usage_gap_count: 0,
                },
                "rollup writes must roll back with every Envelope failpoint"
            );
        }
    }

    #[tokio::test]
    async fn sqlite_ambiguous_commit_and_concurrent_races_resolve_by_receipt() {
        let database = TestDatabase::new_sqlite(
            "evidence-ambiguous-race.sqlite",
            1,
            crate::config::DatabaseIoConfig::default(),
        )
        .await;
        let runtime = database.runtime();
        assert_eq!(runtime.background_capacity(), 1);

        let ambiguous_id = "2a1cc9e5-12f7-45eb-a020-71a0b742fef0";
        let ambiguous =
            full_diagnostic_envelope(models_list_record_fixture(ambiguous_id, 1_700_000_003_000));
        let ambiguous_outcome = RequestRecordRepository::persist_envelope_with_failpoint(
            runtime.as_ref(),
            &ambiguous,
            PersistEnvelopeFailpoint::AfterCommitAmbiguous,
        )
        .await
        .expect("ambiguous post-commit result should resolve through receipt");
        let ambiguous_record_id = match ambiguous_outcome {
            PersistOutcome::AlreadyPersisted { request_record_id } => request_record_id,
            other => panic!("ambiguous commit resolved as {other:?}"),
        };
        assert_eq!(
            evidence_storage_facts(&database, ambiguous_id)
                .await
                .receipt_count,
            1
        );
        assert_eq!(
            diagnostic_storage_facts(&database, ambiguous_id).await,
            full_diagnostic_storage_facts()
        );

        let same_id = "2b1cc9e5-12f7-45eb-a020-71a0b742fef1";
        let same = Arc::new(full_diagnostic_envelope(models_list_record_fixture(
            same_id,
            1_700_000_003_001,
        )));
        let (left, right) = tokio::join!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
            RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
        );
        let outcomes = [left.unwrap(), right.unwrap()];
        let same_record_id = outcomes
            .iter()
            .find_map(|outcome| match outcome {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => Some(*request_record_id),
                _ => None,
            })
            .expect("one same-digest contender should insert");
        assert_insert_and_idempotent(&outcomes, same_record_id);
        assert_eq!(
            diagnostic_storage_facts(&database, same_id).await,
            full_diagnostic_storage_facts()
        );

        let conflict_id = "2c1cc9e5-12f7-45eb-a020-71a0b742fef2";
        let first =
            full_diagnostic_envelope(models_list_record_fixture(conflict_id, 1_700_000_003_002));
        let second = conflicting_envelope(&first);
        let (left, right) = tokio::join!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &first),
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &second),
        );
        let outcomes = [left.unwrap(), right.unwrap()];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    PersistOutcome::Conflict {
                        conflict_kind: EvidenceConflictKind::ConflictingTerminal,
                        ..
                    }
                ))
                .count(),
            1,
            "different-digest SQLite outcomes: {outcomes:?}"
        );
        assert_eq!(
            evidence_storage_facts(&database, conflict_id)
                .await
                .receipt_count,
            1
        );
        assert_eq!(
            diagnostic_storage_facts(&database, conflict_id).await,
            full_diagnostic_storage_facts()
        );
        assert!(ambiguous_record_id > 0);
    }

    #[test]
    fn cursor_round_trip_is_unpadded_and_bound_to_canonical_filters() {
        let filters = RequestRecordListFilters {
            api_key_id: Some(42),
            status: Some(RequestRecordStatus::Error),
            ..Default::default()
        };
        let fingerprint = filters_fingerprint(&filters).expect("fingerprint should build");
        let cursor = KeysetCursor {
            received_at: 1_700_000_000_000,
            record_id: 99,
        };
        let encoded = encode_cursor(cursor, &fingerprint).expect("cursor should encode");

        assert!(!encoded.contains('='));
        assert_eq!(
            decode_cursor(&encoded, &fingerprint).expect("cursor should decode"),
            cursor
        );
    }

    #[test]
    fn cursor_rejects_filter_mismatch_unknown_version_range_and_malformed_payloads() {
        let fingerprint = filters_fingerprint(&RequestRecordListFilters::default())
            .expect("fingerprint should build");
        let mismatch = encode_cursor(
            KeysetCursor {
                received_at: 1,
                record_id: 1,
            },
            "different",
        )
        .expect("cursor should encode");
        assert_eq!(
            decode_cursor(&mismatch, &fingerprint),
            Err(CursorCodecError::FilterMismatch)
        );

        for payload in [
            serde_json::json!({
                "version": 2,
                "received_at": 1,
                "record_id": 1,
                "filters_fingerprint": fingerprint,
            }),
            serde_json::json!({
                "version": 1,
                "received_at": -1,
                "record_id": 1,
                "filters_fingerprint": fingerprint,
            }),
            serde_json::json!({
                "version": 1,
                "received_at": 1,
                "record_id": 1,
                "filters_fingerprint": fingerprint,
                "unknown": true,
            }),
        ] {
            let encoded = URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&payload).expect("test cursor payload should serialize"),
            );
            assert!(decode_cursor(&encoded, &fingerprint).is_err());
        }
        assert_eq!(
            decode_cursor("%%%", &fingerprint),
            Err(CursorCodecError::InvalidEncoding)
        );
    }

    #[test]
    fn filter_fingerprint_is_stable_and_excludes_paging() {
        let filters = RequestRecordListFilters {
            request_id: Some("2f1cc9e5-12f7-45eb-a020-71a0b742fef2".to_string()),
            ..Default::default()
        };

        assert_eq!(
            filters_fingerprint(&filters).expect("first fingerprint should build"),
            filters_fingerprint(&filters).expect("second fingerprint should build")
        );
    }

    #[tokio::test]
    async fn sqlite_repository_inserts_once_reads_by_request_id_and_rejects_update() {
        let database =
            crate::database::TestDatabase::new_sqlite_default("request-record-immutable.sqlite")
                .await;
        let runtime = database.runtime();
        let record = success_record("2f1cc9e5-12f7-45eb-a020-71a0b742fef2", 1_700_000_000_000);

        let inserted = RequestRecordRepository::insert(runtime.as_ref(), &record)
            .await
            .expect("record should insert without mutable configuration rows");
        assert_eq!(inserted.request_id, record.request_id.as_str());
        assert_eq!(inserted.status, RequestRecordStatus::Success);
        assert_eq!(inserted.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(inserted.visibility, ResponseVisibility::HeadersCommitted);
        assert_eq!(
            inserted.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(inserted.downstream_http_status, Some(200));
        assert_eq!(
            inserted.provider_name.as_deref(),
            Some("deleted-later-provider")
        );
        assert_eq!(inserted.completed_at - inserted.received_at, 50);
        assert!(inserted.persisted_at > 0);

        let fetched = RequestRecordRepository::get_by_request_id(
            runtime.as_ref(),
            record.request_id.as_str(),
        )
        .await
        .expect("record should read by public request id");
        assert_eq!(fetched.request_id, inserted.request_id);
        assert_eq!(fetched.provider_id, Some(201));
        assert_eq!(fetched.model_id, Some(301));
        assert_eq!(fetched.source_id, Some(401));
        assert_eq!(
            fetched.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(fetched.downstream_http_status, Some(200));

        assert!(
            matches!(
                RequestRecordRepository::insert(runtime.as_ref(), &record).await,
                Err(BaseError::DatabaseDup(_))
            ),
            "duplicate request id must be rejected"
        );
        assert!(
            database
                .execute_sqlite_batch(format!(
                    "UPDATE request_record SET api_key_name = 'mutated' WHERE request_id = '{}';",
                    record.request_id.as_str()
                ))
                .await
                .is_err(),
            "physical updates must be rejected by the immutable trigger"
        );
    }

    #[tokio::test]
    async fn sqlite_keyset_list_has_no_duplicates_or_gaps_for_equal_timestamps() {
        let database =
            crate::database::TestDatabase::new_sqlite_default("request-record-keyset.sqlite").await;
        let runtime = database.runtime();
        let received_at = 1_700_000_000_100;
        for request_id in [
            "2f1cc9e5-12f7-45eb-a020-71a0b742fef2",
            "3f1cc9e5-12f7-45eb-a020-71a0b742fef3",
            "4f1cc9e5-12f7-45eb-a020-71a0b742fef4",
        ] {
            RequestRecordRepository::insert(
                runtime.as_ref(),
                &success_record(request_id, received_at),
            )
            .await
            .expect("record should insert");
        }

        let first = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .expect("first page should query");
        assert_eq!(first.items.len(), 2);
        let cursor = first.next_cursor.expect("first page should continue");

        let second = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                cursor: Some(cursor),
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .expect("second page should query");
        assert_eq!(second.items.len(), 1);
        assert!(second.next_cursor.is_none());

        let request_ids = first
            .items
            .iter()
            .chain(second.items.iter())
            .map(|item| item.request_id.as_str())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(request_ids.len(), 3);
    }

    #[tokio::test]
    async fn sqlite_list_applies_every_typed_filter_and_range() {
        let database =
            crate::database::TestDatabase::new_sqlite_default("request-record-filters.sqlite")
                .await;
        let runtime = database.runtime();
        let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
        let received_at = 1_700_000_000_500;
        RequestRecordRepository::insert(runtime.as_ref(), &success_record(request_id, received_at))
            .await
            .expect("filter fixture should insert");

        let matching_filters = [
            RequestRecordListFilters {
                request_id: Some(request_id.to_string()),
                ..Default::default()
            },
            RequestRecordListFilters {
                client_request_id: Some(format!("client-{request_id}")),
                ..Default::default()
            },
            RequestRecordListFilters {
                api_key_id: Some(101),
                ..Default::default()
            },
            RequestRecordListFilters {
                provider_id: Some(201),
                ..Default::default()
            },
            RequestRecordListFilters {
                model_id: Some(301),
                ..Default::default()
            },
            RequestRecordListFilters {
                source_id: Some(401),
                ..Default::default()
            },
            RequestRecordListFilters {
                provider_key_id: Some(501),
                ..Default::default()
            },
            RequestRecordListFilters {
                operation: Some(RequestOperation::Generation),
                ..Default::default()
            },
            RequestRecordListFilters {
                status: Some(RequestRecordStatus::Success),
                ..Default::default()
            },
            RequestRecordListFilters {
                stream_mode: Some(RequestStreamMode::NonStreaming),
                ..Default::default()
            },
            RequestRecordListFilters {
                downstream_protocol: Some(DownstreamProtocol::Openai),
                ..Default::default()
            },
            RequestRecordListFilters {
                upstream_protocol: Some(UpstreamProtocol::Openai),
                ..Default::default()
            },
            RequestRecordListFilters {
                terminal_stage: Some(ExecutionStage::DownstreamSend),
                ..Default::default()
            },
            RequestRecordListFilters {
                visibility: Some(ResponseVisibility::HeadersCommitted),
                ..Default::default()
            },
            RequestRecordListFilters {
                received_at_from: Some(received_at),
                received_at_to: Some(received_at),
                ..Default::default()
            },
            RequestRecordListFilters {
                total_duration_ms_min: Some(50),
                total_duration_ms_max: Some(50),
                ..Default::default()
            },
        ];
        for filters in matching_filters {
            let page = RequestRecordRepository::list(
                runtime.as_ref(),
                RequestRecordListQuery {
                    filters,
                    ..Default::default()
                },
            )
            .await
            .expect("typed filter should query");
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].request_id, request_id);
        }

        let error_request_id = "6f1cc9e5-12f7-45eb-a020-71a0b742fef6";
        RequestRecordRepository::insert(
            runtime.as_ref(),
            &parse_error_record_fixture(error_request_id, received_at + 1),
        )
        .await
        .expect("error filter fixture should insert");
        let error_page = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                filters: RequestRecordListFilters {
                    error_code: Some(ProxyErrorCode::InvalidRequestError),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .await
        .expect("error code filter should query");
        assert_eq!(error_page.items.len(), 1);
        assert_eq!(error_page.items[0].request_id, error_request_id);

        for limit in [0, 201] {
            assert!(matches!(
                RequestRecordRepository::list(
                    runtime.as_ref(),
                    RequestRecordListQuery {
                        limit: Some(limit),
                        ..Default::default()
                    },
                )
                .await,
                Err(BaseError::ParamInvalid(_))
            ));
        }
    }

    #[tokio::test]
    async fn sqlite_constraints_reject_invalid_timing_and_partial_snapshots() {
        let database =
            crate::database::TestDatabase::new_sqlite_default("request-record-constraints.sqlite")
                .await;
        let common = "
            client_request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
            operation, downstream_protocol, stream_mode, downstream_method,
            status, terminal_stage, visibility, error_code, error_http_status,
            error_summary, error_summary_truncated, error_summary_original_bytes,
            received_at, completed_at, total_duration_ms";

        let invalid_timing = format!(
            "INSERT INTO request_record (request_id, {common}) VALUES (
                '5f1cc9e5-12f7-45eb-a020-71a0b742fef5',
                'client-5', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 109, 10
            );"
        );
        assert!(database.execute_sqlite_batch(invalid_timing).await.is_err());

        let partial_target = format!(
            "INSERT INTO request_record (request_id, {common}, provider_id) VALUES (
                '6f1cc9e5-12f7-45eb-a020-71a0b742fef6',
                'client-6', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 110, 10, 2
            );"
        );
        assert!(database.execute_sqlite_batch(partial_target).await.is_err());

        let invalid_status = format!(
            "INSERT INTO request_record (request_id, {common}) VALUES (
                '7f1cc9e5-12f7-45eb-a020-71a0b742fef7',
                'client-7', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'PENDING', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 110, 10
            );"
        );
        assert!(database.execute_sqlite_batch(invalid_status).await.is_err());

        let success_without_target = "
            INSERT INTO request_record (
                request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                operation, downstream_protocol, stream_mode, downstream_method,
                status, terminal_stage, visibility,
                received_at, completed_at, total_duration_ms
            ) VALUES (
                '9f1cc9e5-12f7-45eb-a020-71a0b742fef9',
                1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'SUCCESS', 'downstream_send', 'headers_committed',
                100, 110, 10
            );";
        assert!(
            database
                .execute_sqlite_batch(success_without_target)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    #[ignore = "requires the dedicated R4.6 PostgreSQL 17 database"]
    async fn postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract() {
        const DATABASE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
        const DATABASE_USER: &str = "postgres";

        let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
            panic!("{DATABASE_URL_ENV} must point to the dedicated R4.6 PostgreSQL 17 database")
        });
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            DATABASE_NAME,
            DATABASE_USER,
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        let runtime = database.runtime();
        assert_eq!(runtime.backend(), DatabaseBackendKind::Postgres);
        assert!(runtime.background_capacity() >= 1);

        for (index, failpoint) in [
            PersistEnvelopeFailpoint::AfterRequestRecordInsert,
            PersistEnvelopeFailpoint::AfterUsageFactInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactLineInsert,
            PersistEnvelopeFailpoint::AfterInitialCostFactIssueInsert,
            PersistEnvelopeFailpoint::AfterReportedCostEvidenceInsert,
            PersistEnvelopeFailpoint::AfterDiagnosticEventInsert,
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Source),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Acl),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::Governance,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::Usage),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::ProviderKey,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchEvaluation,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchLayer,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(DiagnosticDetailTable::PatchRule),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::PatchConflict,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::TransformSegment,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::TransformIssue,
            ),
            PersistEnvelopeFailpoint::AfterDiagnosticDetailInsert(
                DiagnosticDetailTable::Truncation,
            ),
            PersistEnvelopeFailpoint::AfterArtifactInsert,
            PersistEnvelopeFailpoint::AfterReceiptInsert,
        ]
        .into_iter()
        .enumerate()
        {
            let request_id = format!("3a1cc9e5-12f7-45eb-a020-{index:012x}");
            let candidate = full_rated_diagnostic_envelope(success_record(
                &request_id,
                1_700_000_004_000 + index as i64,
            ));
            assert_eq!(
                RequestRecordRepository::persist_envelope_with_failpoint(
                    runtime.as_ref(),
                    &candidate,
                    failpoint,
                )
                .await,
                Err(EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Invariant,
                })
            );
            assert_eq!(
                evidence_storage_facts(&database, &request_id).await,
                EvidenceStorageFacts {
                    record_count: 0,
                    usage_fact_count: 0,
                    cost_fact_count: 0,
                    cost_fact_line_count: 0,
                    cost_fact_issue_count: 0,
                    reported_cost_evidence_count: 0,
                    receipt_count: 0,
                    artifact_count: 0,
                    receipt_schema_version: None,
                    receipt_artifact_count: None,
                    receipt_usage_fact_present: None,
                    receipt_cost_fact_present: None,
                    receipt_credit_settlement_present: None,
                    receipt_credit_transaction_count: None,
                    record_persisted_at: None,
                    receipt_persisted_at: None,
                }
            );
            assert_eq!(
                diagnostic_storage_facts(&database, &request_id).await,
                empty_diagnostic_storage_facts()
            );
        }

        let request_id = "3a1cc9e5-12f7-45eb-a020-71a0b742fefa";
        let received_at = 1_700_000_004_100;
        let first = full_diagnostic_envelope(success_record(request_id, received_at));
        let request_record_id =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
                .await
                .expect("PostgreSQL first Envelope should persist")
            {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => request_record_id,
                other => panic!("PostgreSQL first persistence returned {other:?}"),
            };
        let first_facts = evidence_storage_facts(&database, request_id).await;
        assert_eq!(first_facts.record_count, 1);
        assert_eq!(first_facts.usage_fact_count, 1);
        assert_eq!(first_facts.cost_fact_count, 1);
        assert_eq!(first_facts.reported_cost_evidence_count, 1);
        assert_eq!(first_facts.receipt_count, 1);
        assert_eq!(first_facts.artifact_count, 2);
        assert_eq!(first_facts.receipt_schema_version, Some(11));
        assert_eq!(first_facts.receipt_artifact_count, Some(2));
        assert_eq!(first_facts.receipt_usage_fact_present, Some(true));
        assert_eq!(
            RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), request_id)
                .await
                .expect("PostgreSQL typed Artifact metadata should reconstruct")
                .len(),
            2,
        );
        assert_eq!(
            first_facts.record_persisted_at,
            first_facts.receipt_persisted_at
        );
        let first_diagnostic_facts = diagnostic_storage_facts(&database, request_id).await;
        assert_eq!(first_diagnostic_facts, full_diagnostic_storage_facts());
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
                .await
                .unwrap(),
            PersistOutcome::AlreadyPersisted { request_record_id }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id).await,
            first_facts
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts
        );
        assert_eq!(
            RequestRecordRepository::persist_envelope(
                runtime.as_ref(),
                &conflicting_envelope(&first),
            )
            .await
            .unwrap(),
            PersistOutcome::Conflict {
                existing_request_record_id: request_record_id,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts
        );
        let diagnostic_conflict = conflicting_diagnostic_envelope(&first);
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &diagnostic_conflict)
                .await
                .unwrap(),
            PersistOutcome::Conflict {
                existing_request_record_id: request_record_id,
                conflict_kind: EvidenceConflictKind::ConflictingTerminal,
            }
        );
        assert_eq!(
            diagnostic_storage_facts(&database, request_id).await,
            first_diagnostic_facts
        );

        let ambiguous_id = "3b1cc9e5-12f7-45eb-a020-71a0b742fefb";
        let ambiguous =
            full_diagnostic_envelope(models_list_record_fixture(ambiguous_id, 1_700_000_004_101));
        assert!(matches!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &ambiguous,
                PersistEnvelopeFailpoint::AfterCommitAmbiguous,
            )
            .await
            .unwrap(),
            PersistOutcome::AlreadyPersisted { .. }
        ));
        assert_eq!(
            diagnostic_storage_facts(&database, ambiguous_id).await,
            full_diagnostic_storage_facts()
        );

        let legacy_id = "3c1cc9e5-12f7-45eb-a020-71a0b742fefc";
        let legacy_record = models_list_record_fixture(legacy_id, 1_700_000_004_102);
        let legacy = RequestRecordRepository::insert_record_without_receipt_for_test(
            runtime.as_ref(),
            &legacy_record,
        )
        .await
        .expect("PostgreSQL Record-without-receipt fixture should insert");
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
                .await
                .unwrap(),
            PersistOutcome::Conflict {
                existing_request_record_id: legacy.record_id,
                conflict_kind: EvidenceConflictKind::RecordWithoutReceipt,
            }
        );

        let same_id = "3d1cc9e5-12f7-45eb-a020-71a0b742fefd";
        let same = Arc::new(full_diagnostic_envelope(models_list_record_fixture(
            same_id,
            1_700_000_004_103,
        )));
        let (left, right) = tokio::join!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
            RequestRecordRepository::persist_envelope(runtime.as_ref(), same.as_ref()),
        );
        let outcomes = [left.unwrap(), right.unwrap()];
        let same_record_id = outcomes
            .iter()
            .find_map(|outcome| match outcome {
                PersistOutcome::Inserted {
                    request_record_id, ..
                } => Some(*request_record_id),
                _ => None,
            })
            .expect("one PostgreSQL same-digest contender should insert");
        assert_insert_and_idempotent(&outcomes, same_record_id);
        assert_eq!(
            diagnostic_storage_facts(&database, same_id).await,
            full_diagnostic_storage_facts()
        );

        let conflict_id = "3e1cc9e5-12f7-45eb-a020-71a0b742fefe";
        let left_envelope =
            full_diagnostic_envelope(models_list_record_fixture(conflict_id, 1_700_000_004_104));
        let right_envelope = conflicting_envelope(&left_envelope);
        assert_ne!(
            left_envelope.content_sha256(),
            right_envelope.content_sha256()
        );
        let (left, right) = tokio::join!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &left_envelope),
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &right_envelope),
        );
        let outcomes = [left.unwrap(), right.unwrap()];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(outcome, PersistOutcome::Inserted { .. }))
                .count(),
            1,
            "different-digest PostgreSQL outcomes: {outcomes:?}"
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    PersistOutcome::Conflict {
                        conflict_kind: EvidenceConflictKind::ConflictingTerminal,
                        ..
                    }
                ))
                .count(),
            1,
            "different-digest PostgreSQL outcomes: {outcomes:?}"
        );
        let conflict_facts = evidence_storage_facts(&database, conflict_id).await;
        assert_eq!(conflict_facts.record_count, 1);
        assert_eq!(conflict_facts.usage_fact_count, 0);
        assert_eq!(conflict_facts.receipt_count, 1);
        assert_eq!(conflict_facts.artifact_count, 2);
        assert_eq!(conflict_facts.receipt_schema_version, Some(11));
        assert_eq!(conflict_facts.receipt_artifact_count, Some(2));
        assert_eq!(conflict_facts.receipt_usage_fact_present, Some(false));
        assert_eq!(
            conflict_facts.record_persisted_at,
            conflict_facts.receipt_persisted_at
        );
        assert_eq!(
            diagnostic_storage_facts(&database, conflict_id).await,
            full_diagnostic_storage_facts()
        );
    }

    #[tokio::test]
    #[ignore = "requires a dedicated PostgreSQL 17 database"]
    async fn postgres_repository_and_constraints_match_sqlite_contract() {
        use diesel::{Connection, PgConnection, connection::SimpleConnection};

        const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const POSTGRES_SMOKE_DATABASE: &str = "cyder_r1_migration_smoke";
        let database_url = std::env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
        });
        crate::database::TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_SMOKE_DATABASE,
            "postgres",
        );
        let database = crate::database::TestDatabase::new_postgres(&database_url).await;
        let runtime = database.runtime();
        let received_at = 1_700_000_000_200;
        let request_ids = [
            "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
            "bf1cc9e5-12f7-45eb-a020-71a0b742fefb",
            "cf1cc9e5-12f7-45eb-a020-71a0b742fefc",
        ];
        for request_id in request_ids {
            RequestRecordRepository::insert(
                runtime.as_ref(),
                &success_record(request_id, received_at),
            )
            .await
            .expect("PostgreSQL record should insert without mutable configuration rows");
        }

        let fetched = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_ids[0])
            .await
            .expect("PostgreSQL record should read by public request id");
        assert_eq!(fetched.status, RequestRecordStatus::Success);
        assert_eq!(fetched.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(fetched.visibility, ResponseVisibility::HeadersCommitted);
        assert_eq!(fetched.provider_id, Some(201));
        assert_eq!(fetched.model_id, Some(301));
        assert_eq!(fetched.source_id, Some(401));
        assert!(fetched.persisted_at > 0);

        assert!(matches!(
            RequestRecordRepository::insert(
                runtime.as_ref(),
                &success_record(request_ids[0], received_at),
            )
            .await,
            Err(BaseError::DatabaseDup(_))
        ));

        let first = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .expect("first PostgreSQL keyset page should query");
        let second = RequestRecordRepository::list(
            runtime.as_ref(),
            RequestRecordListQuery {
                cursor: first.next_cursor.clone(),
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .expect("second PostgreSQL keyset page should query");
        let listed_ids = first
            .items
            .iter()
            .chain(second.items.iter())
            .map(|item| item.request_id.as_str())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(listed_ids.len(), 3);

        let mut connection = PgConnection::establish(&database_url)
            .expect("PostgreSQL constraint connection should establish");
        assert!(
            connection
                .batch_execute(&format!(
                    "UPDATE request_record SET api_key_name = 'mutated' WHERE request_id = '{}';",
                    request_ids[0]
                ))
                .is_err(),
            "PostgreSQL physical updates must be rejected"
        );
        assert!(
            connection
                .batch_execute(
                    "INSERT INTO request_record (
                        request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                        operation, downstream_protocol, stream_mode, downstream_method,
                        status, terminal_stage, visibility,
                        received_at, completed_at, total_duration_ms
                     ) VALUES (
                        'df1cc9e5-12f7-45eb-a020-71a0b742fefd',
                        1, 'key', 'cyde', 'last',
                        'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                        'SUCCESS', 'downstream_send', 'headers_committed',
                        100, 110, 10
                     );",
                )
                .is_err(),
            "PostgreSQL must reject success without a target/upstream snapshot"
        );
    }
}
