use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::{
    controller::BaseError,
    db_object_no_default,
    schema::enum_def::{
        DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, TimeoutPhase,
        UpstreamProfileType, UpstreamProtocol,
    },
    service::request_evidence::{RequestRecord as DomainRequestRecord, UrlSnapshot},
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

impl RequestRecordRow {
    /// Internal persistence identity used only by the writer/metrics boundary.
    pub(crate) const fn internal_record_id(&self) -> i64 {
        self.record_id
    }
}

impl RequestRecordRepository {
    pub(crate) async fn insert(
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
    use super::*;
    use crate::service::request_evidence::RequestRecord;

    fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
        success_record_fixture(request_id, received_at)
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
