#[cfg(any(test, feature = "test-support"))]
use super::error::map_insert_error;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct KeysetCursor {
    pub(super) received_at: i64,
    pub(super) record_id: i64,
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
pub(super) enum CursorCodecError {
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

impl RequestRecordRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn receipt_schema_version_for_test(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<i32> {
        let request_id = request_id.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::schema_version),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to read evidence receipt schema version: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert(
        database: &DatabaseRuntime,
        record: &DomainRequestRecord,
    ) -> DbResult<RequestRecordRow> {
        let envelope = cyder_domain::request_evidence::EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            Vec::new(),
        )
        .map_err(|error| PersistenceError::InternalServerError(Some(error.to_string())))?;
        let request_record_id = match Self::persist_envelope(database, &envelope).await {
            Ok(PersistOutcome::Inserted {
                request_record_id, ..
            }) => request_record_id,
            Ok(PersistOutcome::AlreadyPersisted { .. } | PersistOutcome::Conflict { .. }) => {
                return Err(PersistenceError::DatabaseDup(Some(
                    "request_id already has an immutable RequestRecord".to_string(),
                )));
            }
            Err(error) => {
                return Err(PersistenceError::DatabaseFatal(Some(format!(
                    "evidence persistence failed ({})",
                    error.category().as_str()
                ))));
            }
        };
        Self::get_by_record_id_for_metrics(database, request_record_id).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_record_without_receipt_for_test(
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

    pub async fn get_by_request_id(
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
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("RequestRecord {request_id} was not found")),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read request record {request_id}: {other}"
                                ))),
                            })
                    })
                })
            })
            .await
    }

    pub async fn load_request_ids_by_record_ids(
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

    pub async fn get_with_usage_fact_by_request_id(
        database: &DatabaseRuntime,
        request_id: &str,
    ) -> DbResult<(RequestRecordRow, Option<UsageFact>)> {
        let row = Self::get_by_request_id(database, request_id).await?;
        let usage_fact =
            UsageFactRepository::load_for_request_record(database, row.record_id).await?;
        Ok((row, usage_fact))
    }

    pub async fn get_by_record_id_for_metrics(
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
                                diesel::result::Error::NotFound => PersistenceError::NotFound(
                                    Some(format!("RequestRecord {record_id} was not found")),
                                ),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to read RequestRecord {record_id}: {other}"
                                ))),
                            })
                    })
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        request: RequestRecordListQuery,
    ) -> DbResult<RequestRecordListPage> {
        validate_filters(&request.filters)?;
        let limit = request.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(Some(format!(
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
                            query = query.filter(
                                request_record::dsl::operation.eq(DbRequestOperation::from(value)),
                            );
                        }
                        if let Some(value) = filters.status {
                            query = query.filter(
                                request_record::dsl::status.eq(DbRequestRecordStatus::from(value)),
                            );
                        }
                        if let Some(value) = filters.stream_mode {
                            query = query.filter(
                                request_record::dsl::stream_mode
                                    .eq(DbRequestStreamMode::from(value)),
                            );
                        }
                        if let Some(value) = filters.downstream_protocol {
                            query = query.filter(
                                request_record::dsl::downstream_protocol
                                    .eq(DbDownstreamProtocol::from(value)),
                            );
                        }
                        if let Some(value) = filters.upstream_protocol {
                            query = query.filter(
                                request_record::dsl::upstream_protocol
                                    .eq(DbUpstreamProtocol::from(value)),
                            );
                        }
                        if let Some(value) = filters.terminal_stage {
                            query = query.filter(
                                request_record::dsl::terminal_stage
                                    .eq(DbExecutionStage::from(value)),
                            );
                        }
                        if let Some(value) = filters.visibility {
                            query = query.filter(
                                request_record::dsl::visibility
                                    .eq(DbResponseVisibility::from(value)),
                            );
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
                            PersistenceError::DatabaseFatal(Some(format!(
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
                        .map_err(|error| {
                            PersistenceError::InternalServerError(Some(error.to_string()))
                        })?;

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
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "{name} range must be non-negative"
            ))));
        }
        if let (Some(minimum), Some(maximum)) = (minimum, maximum)
            && minimum > maximum
        {
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "{name} minimum must not exceed maximum"
            ))));
        }
    }
    Ok(())
}

pub(super) fn filters_fingerprint(filters: &RequestRecordListFilters) -> DbResult<String> {
    let mut canonical = BTreeMap::<&str, serde_json::Value>::new();
    macro_rules! include_filter {
        ($name:literal, $value:expr) => {
            if let Some(value) = $value {
                canonical.insert(
                    $name,
                    serde_json::to_value(value).map_err(|error| {
                        PersistenceError::InternalServerError(Some(format!(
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
        PersistenceError::InternalServerError(Some(format!(
            "Failed to encode canonical request record filters: {error}"
        )))
    })?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(super) fn encode_cursor(
    cursor: KeysetCursor,
    fingerprint: &str,
) -> Result<String, CursorCodecError> {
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

pub(super) fn decode_cursor(
    value: &str,
    fingerprint: &str,
) -> Result<KeysetCursor, CursorCodecError> {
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

fn cursor_error(error: CursorCodecError) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(error.to_string()))
}
