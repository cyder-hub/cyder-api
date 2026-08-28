use super::*;

impl CostFactRepository {
    pub async fn insert_once(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::insert(database, request_record_id, fact, None).await
    }

    #[cfg(test)]
    pub(crate) async fn insert_once_at(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
        created_at: i64,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::insert(database, request_record_id, fact, Some(created_at)).await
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
        let cost_fact_id = database.id_generator().generate_id();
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
                            .map_err(|source| db_error("find CostFact fingerprint", source))?
                            .map(|row| row.from_db());
                            if let Some(parent) = existing {
                                let aggregate = load_one_aggregate!(conn, parent)?;
                                if aggregate.fact != fact {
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
                            let (parent, lines, issues) = encode_aggregate(
                                cost_fact_id,
                                request_record_id,
                                created_at,
                                &fact,
                            )?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(cost_fact::table)
                                    .values(CostFactRowDb::to_db(&parent)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CostFact", source))?;
                            if affected != 1 {
                                return Err(integrity("CostFact parent insert affected no row"));
                            }
                            for line in &lines {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_fact_line::table)
                                        .values(CostFactLineRowDb::to_db(line)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert CostFact line", source))?;
                            }
                            for issue in &issues {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_fact_issue::table)
                                        .values(CostFactIssueRowDb::to_db(issue)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert CostFact issue", source))?;
                            }
                            Ok(AppendCostFactResult {
                                aggregate: PersistedCostFact {
                                    id: cost_fact_id,
                                    request_record_id,
                                    created_at,
                                    fact,
                                },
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
                        let parent = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CostFact", source))?
                        .map(|row| row.from_db());
                        match parent {
                            Some(parent) => load_one_aggregate!(&mut **conn, parent).map(Some),
                            None => Ok(None),
                        }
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
        let fingerprint = fingerprint.as_hex();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let parent = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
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
                        match parent {
                            Some(parent) => load_one_aggregate!(&mut **conn, parent).map(Some),
                            None => Ok(None),
                        }
                    })
                })
            })
            .await
    }
}
