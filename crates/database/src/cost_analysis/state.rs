use super::*;

impl CostAnalysisRepository {
    pub fn ensure_readable_state(
        state: &CostAnalysisProjectionStateRow,
    ) -> Result<(), CostAnalysisRepositoryError> {
        validate_state(state)?;
        if state.mode != "READY" {
            return Err(CostAnalysisRepositoryError::ProjectionUnavailable);
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_projection_for_test(
        database: &DatabaseRuntime,
        request_record_id: i64,
        source_fingerprint: Option<String>,
        api_key_name: Option<String>,
    ) -> Result<(), CostAnalysisRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                        let affected = match (source_fingerprint, api_key_name) {
                            (Some(fingerprint), None) => diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_request_projection::table.filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    ),
                                )
                                .set(
                                    cost_analysis_request_projection::dsl::source_fingerprint
                                        .eq(fingerprint.into_bytes().into_iter().take(32).collect::<Vec<_>>()),
                                ),
                                &mut **conn,
                            )
                            .await,
                            (None, Some(name)) => diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_measure_projection::table.filter(
                                        cost_analysis_measure_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    ),
                                )
                                .set(cost_analysis_measure_projection::dsl::detail_payload.eq(name)),
                                &mut **conn,
                            )
                            .await,
                            _ => return Err(integrity("invalid test projection corruption")),
                        }
                        .map_err(|source| {
                            db_error("corrupt test cost analysis projection", source)
                        })?;
                        if affected != 1 {
                            return Err(integrity("test projection corruption missed row"));
                        }
                        Ok(())
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn load_projection(
        database: &DatabaseRuntime,
        request_record_id: i64,
        workload: DatabaseWorkload,
    ) -> Result<Option<StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
        if request_record_id <= 0 {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let projection = diesel_async::RunQueryDsl::first::<(
                                CostAnalysisRequestProjectionRowDb,
                                CostAnalysisMeasureProjectionRowDb,
                            )>(
                                cost_analysis_request_projection::table
                                    .inner_join(
                                        cost_analysis_measure_projection::table.on(
                                            cost_analysis_measure_projection::dsl::request_record_id
                                                .eq(cost_analysis_request_projection::dsl::request_record_id)
                                        ),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq(request_record_id),
                                    )
                                    .select((
                                        CostAnalysisRequestProjectionRowDb::as_select(),
                                        CostAnalysisMeasureProjectionRowDb::as_select(),
                                    )),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load cost analysis projection", source))?
                            .map(|(parent, measure)| {
                                (
                                    CostAnalysisRequestProjectionRowDb::from_db(parent),
                                    CostAnalysisMeasureProjectionRowDb::from_db(measure),
                                )
                            });
                            let Some((parent, measure)) = projection else {
                                let parent_exists = diesel_async::RunQueryDsl::first::<i64>(
                                    cost_analysis_request_projection::table
                                        .filter(
                                            cost_analysis_request_projection::dsl::request_record_id
                                                .eq(request_record_id),
                                        )
                                        .select(
                                            cost_analysis_request_projection::dsl::request_record_id,
                                        ),
                                    &mut **conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("classify missing cost analysis usage child", source)
                                })?
                                .is_some();
                                return if parent_exists {
                                    Err(integrity(format!(
                                        "cost analysis projection {request_record_id} is missing its measure child"
                                    )))
                                } else {
                                    Ok(None)
                                };
                            };
                            Ok(Some(StoredCostAnalysisProjection {
                                parent,
                                measure,
                            }))
                        }
                    )
                })
            })
            .await
    }

    pub async fn load_state(
        database: &DatabaseRuntime,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisProjectionStateRow, CostAnalysisRepositoryError> {
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CostAnalysisProjectionStateRowDb>(
                            cost_analysis_projection_state::table
                                .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                .select(CostAnalysisProjectionStateRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(CostAnalysisProjectionStateRowDb::from_db)
                        .map_err(|source| db_error("load cost analysis projection state", source))
                    })
                })
            })
            .await
    }

    pub async fn compare_and_set_state(
        database: &DatabaseRuntime,
        expected_epoch: i64,
        expected_mode: &str,
        expected_updated_at: i64,
        replacement: &CostAnalysisProjectionStateRow,
        workload: DatabaseWorkload,
    ) -> Result<bool, CostAnalysisRepositoryError> {
        validate_state(replacement)?;
        if expected_epoch <= 0
            || expected_updated_at < 0
            || expected_mode != "READY"
            || replacement.mode != "READY"
            || replacement.active_epoch != expected_epoch
        {
            return Err(integrity("invalid projection state CAS expectation"));
        }
        let expected_mode = expected_mode.to_string();
        let replacement = replacement.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(format!(
                                        "SELECT pg_advisory_xact_lock_shared({COST_ANALYSIS_REBUILD_GATE})"
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("lock cost analysis ready state", source)
                                })?;
                            } else {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        cost_analysis_projection_state::table.filter(
                                            cost_analysis_projection_state::dsl::id.eq(0_i16),
                                        ),
                                    )
                                    .set(
                                        cost_analysis_projection_state::dsl::updated_at.eq(
                                            cost_analysis_projection_state::dsl::updated_at,
                                        ),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("acquire SQLite cost analysis state write", source)
                                })?;
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_projection_state::table
                                        .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                        .filter(
                                            cost_analysis_projection_state::dsl::active_epoch
                                                .eq(expected_epoch),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::mode
                                                .eq(&expected_mode),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::updated_at
                                                .eq(expected_updated_at),
                                        ),
                                )
                                .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                                &mut *conn,
                            )
                            .await
                            .map(|affected| affected == 1)
                            .map_err(|source| {
                                db_error("compare-and-set cost analysis projection state", source)
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
