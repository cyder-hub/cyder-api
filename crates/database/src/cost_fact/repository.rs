use super::*;

impl CostFactRepository {
    pub async fn insert_once(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::insert(database, request_record_id, fact, None).await
    }

    async fn insert(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
        forced_created_at: Option<i64>,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        if request_record_id <= 0 {
            return Err(CostFactRepositoryError::RequestRecordNotFound(
                request_record_id,
            ));
        }
        let fact = fact.clone();
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_request_record!(conn, backend, request_record_id);
                            let existing = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                                cost_fact::table
                                    .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                    .select(CostFactRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find CostFact", source))?
                            .map(|row| row.from_db());
                            if let Some(row) = existing {
                                let aggregate = load_one_aggregate!(row)?;
                                if !has_same_input_fingerprint(&aggregate, &fact) {
                                    return Err(CostFactRepositoryError::ContentConflict(
                                        request_record_id,
                                    ));
                                }
                                return Ok(AppendCostFactResult {
                                    aggregate,
                                    created: false,
                                });
                            }
                            let created_at = forced_created_at
                                .unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                            let row = encode_aggregate(request_record_id, created_at, &fact)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(cost_fact::table)
                                    .values(CostFactRowDb::to_db(&row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CostFact", source))?;
                            if affected != 1 {
                                return Err(integrity("CostFact insert affected no row"));
                            }
                            Ok(AppendCostFactResult {
                                aggregate: decode_aggregate(row)?,
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedCostFact>, CostFactRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CostFact", source))?
                        .map(|row| row.from_db());
                        row.map(decode_aggregate).transpose()
                    })
                })
            })
            .await
    }

    pub async fn load_by_fingerprint(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fingerprint: RatingFingerprint,
    ) -> Result<Option<PersistedCostFact>, CostFactRepositoryError> {
        let fingerprint = fingerprint.as_bytes().to_vec();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .filter(cost_fact::dsl::input_fingerprint.eq(fingerprint))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CostFact by fingerprint", source))?
                        .map(|row| row.from_db());
                        row.map(decode_aggregate).transpose()
                    })
                })
            })
            .await
    }
}
