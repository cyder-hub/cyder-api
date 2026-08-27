use super::*;

impl CostAnalysisRepository {
    pub(crate) async fn write_projection(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(database, projection, workload, false).await
    }

    pub(crate) async fn repair_projection_content(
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
