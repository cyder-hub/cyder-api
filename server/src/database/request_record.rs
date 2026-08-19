use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    DbResult,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::{
    controller::BaseError,
    db_object_no_default,
    schema::enum_def::{
        DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::request_evidence::{
        EvidenceEnvelopeV1, EvidenceErrorCategory, RequestRecord as DomainRequestRecord,
        UrlSnapshot,
    },
};

const CURSOR_VERSION: u8 = 1;
const DEFAULT_LIST_LIMIT: i64 = 50;
const MAX_LIST_LIMIT: i64 = 200;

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
        pub(crate) total_input_tokens: Option<i64>,
        pub(crate) total_output_tokens: Option<i64>,
        pub(crate) input_text_tokens: Option<i64>,
        pub(crate) output_text_tokens: Option<i64>,
        pub(crate) input_image_tokens: Option<i64>,
        pub(crate) output_image_tokens: Option<i64>,
        pub(crate) cache_read_tokens: Option<i64>,
        pub(crate) cache_write_tokens: Option<i64>,
        pub(crate) reasoning_tokens: Option<i64>,
        pub(crate) total_tokens: Option<i64>,
        pub(crate) estimated_cost_nanos: Option<i64>,
        pub(crate) estimated_cost_currency: Option<String>,
        pub(crate) cost_catalog_id: Option<i64>,
        pub(crate) cost_catalog_version_id: Option<i64>,
        pub(crate) cost_snapshot_json: Option<String>,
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
        pub(crate) total_input_tokens: Option<i64>,
        pub(crate) total_output_tokens: Option<i64>,
        pub(crate) input_text_tokens: Option<i64>,
        pub(crate) output_text_tokens: Option<i64>,
        pub(crate) input_image_tokens: Option<i64>,
        pub(crate) output_image_tokens: Option<i64>,
        pub(crate) cache_read_tokens: Option<i64>,
        pub(crate) cache_write_tokens: Option<i64>,
        pub(crate) reasoning_tokens: Option<i64>,
        pub(crate) total_tokens: Option<i64>,
        pub(crate) estimated_cost_nanos: Option<i64>,
        pub(crate) estimated_cost_currency: Option<String>,
        pub(crate) cost_catalog_id: Option<i64>,
        pub(crate) cost_catalog_version_id: Option<i64>,
        pub(crate) cost_snapshot_json: Option<String>,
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
        pub(crate) received_at: i64,
        pub(crate) completed_at: i64,
        pub(crate) total_duration_ms: i64,
        pub(crate) total_tokens: Option<i64>,
        pub(crate) estimated_cost_nanos: Option<i64>,
        pub(crate) estimated_cost_currency: Option<String>,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone)]
    #[diesel(table_name = request_evidence_envelope_receipt)]
    #[diesel(primary_key(request_id))]
    pub struct RequestEvidenceEnvelopeReceiptRow {
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i32,
        pub(crate) content_sha256: String,
        pub(crate) persisted_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_evidence_envelope_receipt)]
    pub struct NewRequestEvidenceEnvelopeReceiptRow {
        pub(crate) request_id: String,
        pub(crate) request_record_id: i64,
        pub(crate) schema_version: i32,
        pub(crate) content_sha256: String,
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
    pub(crate) total_tokens_min: Option<i64>,
    pub(crate) total_tokens_max: Option<i64>,
    pub(crate) estimated_cost_nanos_min: Option<i64>,
    pub(crate) estimated_cost_nanos_max: Option<i64>,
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
    pub(crate) next_cursor: Option<String>,
}

impl RequestRecordRow {
    #[cfg(test)]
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
    LegacyRecordWithoutReceipt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PersistOutcome {
    Inserted {
        request_record_id: i64,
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
enum PersistEnvelopeFailpoint {
    None,
    AfterRequestRecordInsert,
    AfterCostCatalogFreeze,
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
        envelope: &EvidenceEnvelopeV1,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        Self::persist_envelope_inner(database, envelope, PersistEnvelopeFailpoint::None).await
    }

    #[cfg(test)]
    async fn persist_envelope_with_failpoint(
        database: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV1,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        Self::persist_envelope_inner(database, envelope, failpoint).await
    }

    async fn persist_envelope_inner(
        database: &DatabaseRuntime,
        envelope: &EvidenceEnvelopeV1,
        failpoint: PersistEnvelopeFailpoint,
    ) -> Result<PersistOutcome, EvidencePersistenceError> {
        let new_record =
            NewRequestRecordRow::try_from(envelope.request_record()).map_err(|_| {
                EvidencePersistenceError::Permanent {
                    category: EvidenceErrorCategory::Validation,
                }
            })?;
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
        let result = database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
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
                                    // once more before classifying an actual R4.2 winner as legacy.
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
                                        ));
                                    }
                                    return Ok(PersistOutcome::Conflict {
                                        existing_request_record_id,
                                        conflict_kind:
                                            EvidenceConflictKind::LegacyRecordWithoutReceipt,
                                    });
                                }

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

                                if let Some(cost_catalog_version_id) =
                                    new_record.cost_catalog_version_id
                                {
                                    let query = diesel::update(
                                        cost_catalog_versions::table.filter(
                                            cost_catalog_versions::dsl::id
                                                .eq(cost_catalog_version_id)
                                                .and(
                                                    cost_catalog_versions::dsl::first_used_at
                                                        .is_null(),
                                                ),
                                        ),
                                    )
                                    .set((
                                        cost_catalog_versions::dsl::first_used_at
                                            .eq(Some(new_record.received_at)),
                                        cost_catalog_versions::dsl::updated_at
                                            .eq(inserted.persisted_at),
                                    ));
                                    diesel_async::RunQueryDsl::execute(query, &mut *conn).await?;
                                }
                                fail_if(
                                    failpoint,
                                    PersistEnvelopeFailpoint::AfterCostCatalogFreeze,
                                )?;

                                let receipt = NewRequestEvidenceEnvelopeReceiptRow {
                                    request_id: attempt_request_id,
                                    request_record_id: inserted.record_id,
                                    schema_version,
                                    content_sha256: attempt_content_sha256,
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
                                                )
                                            } else {
                                                PersistOutcome::Conflict {
                                                    existing_request_record_id,
                                                    conflict_kind: EvidenceConflictKind::LegacyRecordWithoutReceipt,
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
                    })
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
                            Some(receipt) => {
                                outcome_for_receipt(&receipt, schema_version, &content_sha256)
                            }
                            None => PersistOutcome::Conflict {
                                existing_request_record_id,
                                conflict_kind: EvidenceConflictKind::LegacyRecordWithoutReceipt,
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
        let envelope = EvidenceEnvelopeV1::try_new(record.request_id.clone(), record.clone())
            .map_err(|error| BaseError::InternalServerError(Some(error.to_string())))?;
        let request_record_id = match Self::persist_envelope(database, &envelope).await {
            Ok(PersistOutcome::Inserted { request_record_id }) => request_record_id,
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
    async fn insert_legacy_record_for_test(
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

                            if let Some(cost_catalog_version_id) =
                                new_record.cost_catalog_version_id
                            {
                                let query = diesel::update(
                                    cost_catalog_versions::table.filter(
                                        cost_catalog_versions::dsl::id
                                            .eq(cost_catalog_version_id)
                                            .and(
                                                cost_catalog_versions::dsl::first_used_at
                                                    .is_null(),
                                            ),
                                    ),
                                )
                                .set((
                                    cost_catalog_versions::dsl::first_used_at
                                        .eq(Some(new_record.received_at)),
                                    cost_catalog_versions::dsl::updated_at
                                        .eq(inserted.persisted_at),
                                ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        BaseError::DatabaseFatal(Some(format!(
                                            "Failed to freeze cost catalog version {cost_catalog_version_id} after RequestRecord insert: {error}"
                                        )))
                                    })?;
                            }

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

        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = request_record::table.into_boxed();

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
                        if let Some(value) = filters.total_tokens_min {
                            query = query.filter(
                                request_record::dsl::total_tokens.is_not_null().and(
                                    request_record::dsl::total_tokens
                                        .assume_not_null()
                                        .ge(value),
                                ),
                            );
                        }
                        if let Some(value) = filters.total_tokens_max {
                            query = query.filter(
                                request_record::dsl::total_tokens.is_not_null().and(
                                    request_record::dsl::total_tokens
                                        .assume_not_null()
                                        .le(value),
                                ),
                            );
                        }
                        if let Some(value) = filters.estimated_cost_nanos_min {
                            query = query.filter(
                                request_record::dsl::estimated_cost_nanos.is_not_null().and(
                                    request_record::dsl::estimated_cost_nanos
                                        .assume_not_null()
                                        .ge(value),
                                ),
                            );
                        }
                        if let Some(value) = filters.estimated_cost_nanos_max {
                            query = query.filter(
                                request_record::dsl::estimated_cost_nanos.is_not_null().and(
                                    request_record::dsl::estimated_cost_nanos
                                        .assume_not_null()
                                        .le(value),
                                ),
                            );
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

                        Ok(RequestRecordListPage { items, next_cursor })
                    })
                })
            })
            .await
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

fn outcome_for_receipt(
    receipt: &RequestEvidenceEnvelopeReceiptRow,
    expected_schema_version: i32,
    expected_content_sha256: &str,
) -> PersistOutcome {
    if receipt.schema_version == expected_schema_version
        && receipt.content_sha256 == expected_content_sha256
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
        let usage = record.usage_summary.as_ref();
        let cost = record.cost_summary.as_ref();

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
            total_input_tokens: usage.map(|usage| usage.total_input_tokens),
            total_output_tokens: usage.map(|usage| usage.total_output_tokens),
            input_text_tokens: usage.map(|usage| usage.input_text_tokens),
            output_text_tokens: usage.map(|usage| usage.output_text_tokens),
            input_image_tokens: usage.map(|usage| usage.input_image_tokens),
            output_image_tokens: usage.map(|usage| usage.output_image_tokens),
            cache_read_tokens: usage.map(|usage| usage.cache_read_tokens),
            cache_write_tokens: usage.map(|usage| usage.cache_write_tokens),
            reasoning_tokens: usage.map(|usage| usage.reasoning_tokens),
            total_tokens: usage.map(|usage| usage.total_tokens),
            estimated_cost_nanos: cost.map(|cost| cost.estimated_cost_nanos),
            estimated_cost_currency: cost.map(|cost| cost.estimated_cost_currency.clone()),
            cost_catalog_id: cost.map(|cost| cost.cost_catalog_id),
            cost_catalog_version_id: cost.map(|cost| cost.cost_catalog_version_id),
            cost_snapshot_json: cost
                .map(|cost| serde_json::to_string(&cost.snapshot))
                .transpose()
                .map_err(|error| {
                    BaseError::InternalServerError(Some(format!(
                        "Failed to serialize typed cost snapshot: {error}"
                    )))
                })?,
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
            filters.total_tokens_min,
            filters.total_tokens_max,
            "total_tokens",
        ),
        (
            filters.estimated_cost_nanos_min,
            filters.estimated_cost_nanos_max,
            "estimated_cost_nanos",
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
    include_filter!("estimated_cost_nanos_max", filters.estimated_cost_nanos_max);
    include_filter!("estimated_cost_nanos_min", filters.estimated_cost_nanos_min);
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
    include_filter!("total_tokens_max", filters.total_tokens_max);
    include_filter!("total_tokens_min", filters.total_tokens_min);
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
            ApiKeySnapshot, CostSummary, ModelSnapshot, ProviderKeySnapshot, ProviderSnapshot,
            RequestRecordId, RequestRecordInput, RequestTiming, RequestTimingInput, SourceSnapshot,
            TargetSnapshot, TerminalOutcome, UpstreamSnapshot, UsageSummary, normalize_url,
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
        outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
        timing,
        usage_summary: Some(UsageSummary {
            total_input_tokens: 10,
            total_output_tokens: 20,
            input_text_tokens: 10,
            output_text_tokens: 20,
            input_image_tokens: 0,
            output_image_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 5,
            total_tokens: 35,
        }),
        cost_summary: Some(CostSummary {
            estimated_cost_nanos: 500,
            estimated_cost_currency: "USD".to_string(),
            cost_catalog_id: 601,
            cost_catalog_version_id: 602,
            snapshot: crate::cost::CostSnapshot {
                schema_version: crate::cost::snapshot::COST_SNAPSHOT_SCHEMA_VERSION_V1,
                cost_catalog_id: 601,
                cost_catalog_version_id: 602,
                total_cost_nanos: 500,
                currency: "USD".to_string(),
                detail_lines: Vec::new(),
                unmatched_items: Vec::new(),
                warnings: Vec::new(),
            },
        }),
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
        usage_summary: None,
        cost_summary: None,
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
        usage_summary: None,
        cost_summary: None,
    })
    .expect("parse error record should be valid")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        database::TestDatabase,
        service::request_evidence::{EvidenceEnvelopeV1, RequestRecord},
    };

    #[derive(Debug, PartialEq, Eq)]
    struct EvidenceStorageFacts {
        record_count: i64,
        receipt_count: i64,
        record_persisted_at: Option<i64>,
        receipt_persisted_at: Option<i64>,
        first_used_at: Option<i64>,
    }

    fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
        success_record_fixture(request_id, received_at)
    }

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV1 {
        EvidenceEnvelopeV1::try_new(record.request_id.clone(), record)
            .expect("test RequestRecord should form a valid Envelope")
    }

    fn conflicting_envelope(envelope: &EvidenceEnvelopeV1) -> EvidenceEnvelopeV1 {
        let mut record = envelope.request_record().clone();
        record.client_ip = Some("192.0.2.44".to_string());
        EvidenceEnvelopeV1::try_new(record.request_id.clone(), record)
            .expect("conflicting test Envelope should remain valid")
    }

    async fn evidence_storage_facts(
        database: &TestDatabase,
        request_id: &str,
        cost_catalog_version_id: Option<i64>,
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
                        let first_used_at = if let Some(version_id) = cost_catalog_version_id {
                            diesel_async::RunQueryDsl::first::<Option<i64>>(
                                cost_catalog_versions::table
                                    .find(version_id)
                                    .select(cost_catalog_versions::dsl::first_used_at),
                                &mut **conn,
                            )
                            .await
                            .optional()?
                            .flatten()
                        } else {
                            None
                        };
                        Ok(EvidenceStorageFacts {
                            record_count,
                            receipt_count,
                            record_persisted_at,
                            receipt_persisted_at,
                            first_used_at,
                        })
                    })
                })
            })
            .await
            .expect("evidence storage facts should query")
    }

    async fn seed_sqlite_cost_catalog(database: &TestDatabase) {
        database
            .execute_sqlite_batch(
                "INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                    VALUES (601, 'Evidence transaction catalog', 1, 1);
                 INSERT INTO cost_catalog_versions (
                    id, catalog_id, version, currency, effective_from, first_used_at,
                    is_archived, is_enabled, created_at, updated_at
                 ) VALUES (602, 601, 'v1', 'USD', 1, NULL, 0, 1, 1, 1);",
            )
            .await
            .expect("SQLite cost catalog fixture should insert");
    }

    fn assert_insert_and_idempotent(outcomes: &[PersistOutcome], expected_id: i64) {
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.contains(&PersistOutcome::Inserted {
            request_record_id: expected_id,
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

    #[tokio::test]
    async fn sqlite_persist_envelope_is_atomic_idempotent_and_first_writer_wins() {
        let database = TestDatabase::new_sqlite_default("evidence-persist-envelope.sqlite").await;
        seed_sqlite_cost_catalog(&database).await;
        let runtime = database.runtime();
        assert_eq!(runtime.backend(), DatabaseBackendKind::Sqlite);
        assert!(runtime.background_capacity() >= 1);

        let request_id = "0a1cc9e5-12f7-45eb-a020-71a0b742fef0";
        let received_at = 1_700_000_001_000;
        let first_envelope = envelope(success_record(request_id, received_at));
        let inserted = RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
            .await
            .expect("first Envelope should persist");
        let request_record_id = match inserted {
            PersistOutcome::Inserted { request_record_id } => request_record_id,
            other => panic!("first persistence returned {other:?}"),
        };
        let first_facts = evidence_storage_facts(&database, request_id, Some(602)).await;
        assert_eq!(first_facts.record_count, 1);
        assert_eq!(first_facts.receipt_count, 1);
        assert_eq!(
            first_facts.record_persisted_at,
            first_facts.receipt_persisted_at
        );
        assert_eq!(first_facts.first_used_at, Some(received_at));

        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &first_envelope)
                .await
                .expect("exact Envelope should be idempotent"),
            PersistOutcome::AlreadyPersisted { request_record_id }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id, Some(602)).await,
            first_facts,
            "exact persistence must not rewrite receipt, Record, or Cost freeze"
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
            evidence_storage_facts(&database, request_id, Some(602)).await,
            first_facts,
            "conflict must preserve the first writer"
        );

        let legacy_id = "0b1cc9e5-12f7-45eb-a020-71a0b742fef1";
        let legacy_record = models_list_record_fixture(legacy_id, received_at + 1);
        let legacy = RequestRecordRepository::insert_legacy_record_for_test(
            runtime.as_ref(),
            &legacy_record,
        )
        .await
        .expect("legacy R4.1-style record should insert");
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
                .await
                .expect("legacy collision is a typed outcome"),
            PersistOutcome::Conflict {
                existing_request_record_id: legacy.record_id,
                conflict_kind: EvidenceConflictKind::LegacyRecordWithoutReceipt,
            }
        );
        let legacy_facts = evidence_storage_facts(&database, legacy_id, None).await;
        assert_eq!(legacy_facts.record_count, 1);
        assert_eq!(legacy_facts.receipt_count, 0);
    }

    #[tokio::test]
    async fn sqlite_transaction_failpoints_rollback_all_three_steps() {
        let database =
            TestDatabase::new_sqlite_default("evidence-transaction-rollback.sqlite").await;
        seed_sqlite_cost_catalog(&database).await;
        let runtime = database.runtime();

        for (index, failpoint) in [
            PersistEnvelopeFailpoint::AfterRequestRecordInsert,
            PersistEnvelopeFailpoint::AfterCostCatalogFreeze,
            PersistEnvelopeFailpoint::AfterReceiptInsert,
        ]
        .into_iter()
        .enumerate()
        {
            let request_id = format!("1{index}1cc9e5-12f7-45eb-a020-71a0b742fef{index}");
            let envelope = envelope(success_record(
                &request_id,
                1_700_000_002_000 + index as i64,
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
                evidence_storage_facts(&database, &request_id, Some(602)).await,
                EvidenceStorageFacts {
                    record_count: 0,
                    receipt_count: 0,
                    record_persisted_at: None,
                    receipt_persisted_at: None,
                    first_used_at: None,
                }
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
        let ambiguous = envelope(models_list_record_fixture(ambiguous_id, 1_700_000_003_000));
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
            evidence_storage_facts(&database, ambiguous_id, None)
                .await
                .receipt_count,
            1
        );

        let same_id = "2b1cc9e5-12f7-45eb-a020-71a0b742fef1";
        let same = Arc::new(envelope(models_list_record_fixture(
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
                PersistOutcome::Inserted { request_record_id } => Some(*request_record_id),
                _ => None,
            })
            .expect("one same-digest contender should insert");
        assert_insert_and_idempotent(&outcomes, same_record_id);

        let conflict_id = "2c1cc9e5-12f7-45eb-a020-71a0b742fef2";
        let first = envelope(models_list_record_fixture(conflict_id, 1_700_000_003_002));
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
            evidence_storage_facts(&database, conflict_id, None)
                .await
                .receipt_count,
            1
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
            total_tokens_min: Some(5),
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
            RequestRecordListFilters {
                total_tokens_min: Some(35),
                total_tokens_max: Some(35),
                ..Default::default()
            },
            RequestRecordListFilters {
                estimated_cost_nanos_min: Some(500),
                estimated_cost_nanos_max: Some(500),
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

        let partial_usage = format!(
            "INSERT INTO request_record (request_id, {common}, total_input_tokens) VALUES (
                '8f1cc9e5-12f7-45eb-a020-71a0b742fef8',
                'client-8', 1, 'key', 'cyde', 'last',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', 0, 7, 100, 110, 10, 1
            );"
        );
        assert!(database.execute_sqlite_batch(partial_usage).await.is_err());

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
    #[ignore = "requires the dedicated R4.2 PostgreSQL 17 database"]
    async fn postgres_persist_envelope_matches_atomic_idempotent_race_contract() {
        use diesel::connection::SimpleConnection;

        const DATABASE_URL_ENV: &str = "CYDER_R42_POSTGRES_URL";
        const DATABASE_NAME: &str = "cyder_r42_migration_test";
        const DATABASE_USER: &str = "cyder_r42_test";

        let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
            panic!("{DATABASE_URL_ENV} must point to the dedicated R4.2 PostgreSQL 17 database")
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

        {
            let mut startup = database.startup_connection();
            let crate::database::startup::StartupDatabaseBackend::Postgres(connection) =
                startup.backend_mut()
            else {
                panic!("R4.2 PostgreSQL test opened the wrong backend")
            };
            connection
                .batch_execute(
                    "INSERT INTO cost_catalogs (id, name, created_at, updated_at)
                        VALUES (601, 'Evidence transaction catalog', 1, 1);
                     INSERT INTO cost_catalog_versions (
                        id, catalog_id, version, currency, effective_from, first_used_at,
                        is_archived, is_enabled, created_at, updated_at
                     ) VALUES (602, 601, 'v1', 'USD', 1, NULL, FALSE, TRUE, 1, 1);",
                )
                .expect("PostgreSQL cost catalog fixture should insert");
        }

        for (index, failpoint) in [
            PersistEnvelopeFailpoint::AfterRequestRecordInsert,
            PersistEnvelopeFailpoint::AfterCostCatalogFreeze,
            PersistEnvelopeFailpoint::AfterReceiptInsert,
        ]
        .into_iter()
        .enumerate()
        {
            let request_id = format!("3{index}1cc9e5-12f7-45eb-a020-71a0b742fef{index}");
            let candidate = envelope(success_record(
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
                evidence_storage_facts(&database, &request_id, Some(602)).await,
                EvidenceStorageFacts {
                    record_count: 0,
                    receipt_count: 0,
                    record_persisted_at: None,
                    receipt_persisted_at: None,
                    first_used_at: None,
                }
            );
        }

        let request_id = "3a1cc9e5-12f7-45eb-a020-71a0b742fefa";
        let received_at = 1_700_000_004_100;
        let first = envelope(success_record(request_id, received_at));
        let request_record_id =
            match RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
                .await
                .expect("PostgreSQL first Envelope should persist")
            {
                PersistOutcome::Inserted { request_record_id } => request_record_id,
                other => panic!("PostgreSQL first persistence returned {other:?}"),
            };
        let first_facts = evidence_storage_facts(&database, request_id, Some(602)).await;
        assert_eq!(first_facts.record_count, 1);
        assert_eq!(first_facts.receipt_count, 1);
        assert_eq!(
            first_facts.record_persisted_at,
            first_facts.receipt_persisted_at
        );
        assert_eq!(first_facts.first_used_at, Some(received_at));
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &first)
                .await
                .unwrap(),
            PersistOutcome::AlreadyPersisted { request_record_id }
        );
        assert_eq!(
            evidence_storage_facts(&database, request_id, Some(602)).await,
            first_facts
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

        let ambiguous_id = "3b1cc9e5-12f7-45eb-a020-71a0b742fefb";
        let ambiguous = envelope(models_list_record_fixture(ambiguous_id, 1_700_000_004_101));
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

        let legacy_id = "3c1cc9e5-12f7-45eb-a020-71a0b742fefc";
        let legacy_record = models_list_record_fixture(legacy_id, 1_700_000_004_102);
        let legacy = RequestRecordRepository::insert_legacy_record_for_test(
            runtime.as_ref(),
            &legacy_record,
        )
        .await
        .expect("PostgreSQL legacy R4.1-style record should insert");
        assert_eq!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope(legacy_record),)
                .await
                .unwrap(),
            PersistOutcome::Conflict {
                existing_request_record_id: legacy.record_id,
                conflict_kind: EvidenceConflictKind::LegacyRecordWithoutReceipt,
            }
        );

        let same_id = "3d1cc9e5-12f7-45eb-a020-71a0b742fefd";
        let same = Arc::new(envelope(models_list_record_fixture(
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
                PersistOutcome::Inserted { request_record_id } => Some(*request_record_id),
                _ => None,
            })
            .expect("one PostgreSQL same-digest contender should insert");
        assert_insert_and_idempotent(&outcomes, same_record_id);

        let conflict_id = "3e1cc9e5-12f7-45eb-a020-71a0b742fefe";
        let left_envelope = envelope(models_list_record_fixture(conflict_id, 1_700_000_004_104));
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
        let conflict_facts = evidence_storage_facts(&database, conflict_id, None).await;
        assert_eq!(conflict_facts.record_count, 1);
        assert_eq!(conflict_facts.receipt_count, 1);
        assert_eq!(
            conflict_facts.record_persisted_at,
            conflict_facts.receipt_persisted_at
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
        assert!(
            connection
                .batch_execute(
                    "INSERT INTO request_record (
                        request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                        operation, downstream_protocol, stream_mode, downstream_method,
                        status, terminal_stage, visibility, error_code, error_http_status,
                        error_summary, error_summary_truncated, error_summary_original_bytes,
                        received_at, completed_at, total_duration_ms, total_input_tokens
                     ) VALUES (
                        'ef1cc9e5-12f7-45eb-a020-71a0b742fefe',
                        1, 'key', 'cyde', 'last',
                        'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                        'ERROR', 'parse', 'not_visible', 'invalid_request_error', 400,
                        'invalid', FALSE, 7, 100, 110, 10, 1
                     );",
                )
                .is_err(),
            "PostgreSQL must reject partial usage snapshots"
        );
    }
}
