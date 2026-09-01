use super::*;

#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;

#[cfg(any(test, feature = "test-support"))]
static FAIL_WRITE_AFTER_PARENT_REQUEST_ID: Mutex<Option<String>> = Mutex::new(None);

impl CostAnalysisRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_projection_write_after_parent_once_for_test(request_id: &str) {
        *FAIL_WRITE_AFTER_PARENT_REQUEST_ID
            .lock()
            .expect("cost analysis write failpoint mutex should not be poisoned") =
            Some(request_id.to_string());
    }

    pub async fn write_projection(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(database, projection, workload, false).await
    }

    pub async fn repair_projection_content(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(database, projection, workload, true).await
    }

    async fn write_projection_inner(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
        replace_matching_projection: bool,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        validate_projection(projection)?;
        let parent = projection.parent.clone();
        let usage = projection.usage.clone();
        let gaps = projection.gaps.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        insert_rows(insert_rows),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(format!(
                                            "SELECT pg_advisory_xact_lock({})",
                                            parent.request_record_id
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("lock cost analysis projection", source)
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
                                        db_error("lock SQLite cost analysis projection", source)
                                    })?;
                                }
                                let active_epoch =
                                    diesel_async::RunQueryDsl::first::<i64>(
                                        cost_analysis_projection_state::table
                                            .filter(
                                                cost_analysis_projection_state::dsl::id.eq(1_i16),
                                            )
                                            .select(
                                                cost_analysis_projection_state::dsl::active_epoch,
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load active projection epoch", source)
                                    })?;
                                if parent.projection_epoch < active_epoch {
                                    return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                }
                                if parent.projection_epoch > active_epoch {
                                    return Err(integrity(format!(
                                        "projection epoch {} is not active epoch {active_epoch}",
                                        parent.projection_epoch
                                    )));
                                }
                                let existing =
                                    diesel_async::RunQueryDsl::first::<
                                        CostAnalysisRequestProjectionRowDb,
                                    >(
                                        cost_analysis_request_projection::table
                                            .filter(
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            )
                                            .select(
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|source| {
                                        db_error("load existing cost analysis projection", source)
                                    })?
                                    .map(CostAnalysisRequestProjectionRowDb::from_db);
                                let existing_usage_epoch =
                                    diesel_async::RunQueryDsl::first::<i64>(
                                        cost_analysis_usage_projection::table
                                            .filter(
                                                cost_analysis_usage_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            )
                                            .select(
                                                cost_analysis_usage_projection::dsl::projection_epoch,
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|source| {
                                        db_error(
                                            "load existing cost analysis usage projection",
                                            source,
                                        )
                                    })?;
                                if let Some(existing) = existing.as_ref()
                                    && existing_usage_epoch != Some(existing.projection_epoch)
                                    && !replace_matching_projection
                                {
                                    return Err(integrity(format!(
                                        "RequestRecord {} has a missing or epoch-mismatched usage projection",
                                        parent.request_record_id
                                    )));
                                }
                                let outcome = match existing.as_ref() {
                                    None => ProjectionWriteOutcome::Inserted,
                                    Some(existing)
                                        if existing.projection_epoch > parent.projection_epoch =>
                                    {
                                        return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                    }
                                    Some(existing)
                                        if existing.projection_epoch == parent.projection_epoch =>
                                    {
                                        if existing.source_fingerprint == parent.source_fingerprint {
                                            if replace_matching_projection {
                                                ProjectionWriteOutcome::Replaced
                                            } else {
                                                return Ok(ProjectionWriteOutcome::NoOp);
                                            }
                                        } else if parent.source_changed_at
                                            > existing.source_changed_at
                                        {
                                            ProjectionWriteOutcome::Replaced
                                        } else {
                                            return Err(integrity(format!(
                                                "RequestRecord {} has non-monotonic projection fingerprint at epoch {}",
                                                parent.request_record_id,
                                                parent.projection_epoch
                                            )));
                                        }
                                    }
                                    Some(_) => ProjectionWriteOutcome::Replaced,
                                };
                                if existing.is_some() {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::delete(
                                            cost_analysis_usage_projection::table.filter(
                                                cost_analysis_usage_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error(
                                            "delete replaced cost analysis usage projection",
                                            source,
                                        )
                                    })?;
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::delete(
                                            cost_analysis_request_projection::table.filter(
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("delete replaced cost analysis projection", source)
                                    })?;
                                }
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_analysis_request_projection::table)
                                        .values(CostAnalysisRequestProjectionRowDb::to_db(&parent)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert cost analysis projection", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "cost analysis projection insert affected no row",
                                    ));
                                }
                                #[cfg(any(test, feature = "test-support"))]
                                let inject_failure = {
                                    let mut request_id = FAIL_WRITE_AFTER_PARENT_REQUEST_ID
                                        .lock()
                                        .expect("cost analysis write failpoint mutex should not be poisoned");
                                    if request_id.as_deref() == Some(parent.request_id.as_str()) {
                                        *request_id = None;
                                        true
                                    } else {
                                        false
                                    }
                                };
                                #[cfg(any(test, feature = "test-support"))]
                                if inject_failure {
                                    return Err(integrity(
                                        "injected cost analysis aggregate write failure",
                                    ));
                                }
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_analysis_usage_projection::table)
                                        .values(CostAnalysisUsageProjectionRowDb::to_db(&usage)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert cost analysis usage projection", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "cost analysis usage projection insert affected no row",
                                    ));
                                }
                                if !gaps.is_empty() {
                                    let gap_rows = gaps
                                        .iter()
                                        .map(CostAnalysisGapProjectionRowDb::to_db)
                                        .collect::<Vec<_>>();
                                    let affected = insert_rows!(
                                        &mut *conn,
                                        cost_analysis_gap_projection::table,
                                        &gap_rows
                                    );
                                    if affected != gaps.len() {
                                        return Err(integrity(
                                            "cost analysis gap insert count mismatch",
                                        ));
                                    }
                                }
                                Ok(outcome)
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }
}
