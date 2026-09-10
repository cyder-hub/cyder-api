use super::*;

#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;

#[cfg(any(test, feature = "test-support"))]
static FAIL_WRITE_AFTER_PARENT_REQUEST_ID: Mutex<Option<i64>> = Mutex::new(None);

#[derive(Clone, Copy)]
enum ProjectionWriteAuthorization {
    Ready,
    ReadyRepair,
    Rebuild(CostAnalysisRebuildOwner),
}

impl ProjectionWriteAuthorization {
    const fn permits_repair(self) -> bool {
        matches!(self, Self::ReadyRepair | Self::Rebuild(_))
    }

    const fn requires_exclusive_gate(self) -> bool {
        matches!(self, Self::Rebuild(_))
    }
}

impl CostAnalysisRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_projection_write_after_parent_once_for_test(request_record_id: i64) {
        *FAIL_WRITE_AFTER_PARENT_REQUEST_ID
            .lock()
            .expect("cost analysis write failpoint mutex should not be poisoned") =
            Some(request_record_id);
    }

    pub async fn write_projection(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(
            database,
            projection,
            workload,
            ProjectionWriteAuthorization::Ready,
        )
        .await
    }

    pub async fn repair_projection_content(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        Self::write_projection_inner(
            database,
            projection,
            workload,
            ProjectionWriteAuthorization::ReadyRepair,
        )
        .await
    }

    pub async fn write_rebuild_projection(
        database: &DatabaseRuntime,
        owner: CostAnalysisRebuildOwner,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        if owner.active_epoch <= 0 || owner.started_at < 0 {
            return Err(integrity("invalid cost analysis rebuild owner"));
        }
        Self::write_projection_inner(
            database,
            projection,
            workload,
            ProjectionWriteAuthorization::Rebuild(owner),
        )
        .await
    }

    async fn write_projection_inner(
        database: &DatabaseRuntime,
        projection: &ProjectedCostAnalysisRequest,
        workload: DatabaseWorkload,
        authorization: ProjectionWriteAuthorization,
    ) -> Result<ProjectionWriteOutcome, CostAnalysisRepositoryError> {
        validate_projection(projection)?;
        let parent = projection.parent.clone();
        let measure = projection.measure.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            use diesel_async::AsyncConnection;
                            conn.transaction(async move |conn| {
                                if backend == DatabaseBackendKind::Postgres {
                                    let lock = if authorization.requires_exclusive_gate() {
                                        "pg_advisory_xact_lock"
                                    } else {
                                        "pg_advisory_xact_lock_shared"
                                    };
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(format!(
                                            "SELECT {lock}({COST_ANALYSIS_REBUILD_GATE})"
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("lock cost analysis generation gate", source)
                                    })?;
                                    if !authorization.requires_exclusive_gate() {
                                        diesel_async::RunQueryDsl::execute(
                                            diesel::sql_query(format!(
                                                "SELECT pg_advisory_xact_lock({})",
                                                parent.request_record_id
                                            )),
                                            &mut *conn,
                                        )
                                        .await
                                        .map_err(|source| {
                                            db_error("lock cost analysis request projection", source)
                                        })?;
                                    }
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
                                        db_error("acquire SQLite cost analysis write transaction", source)
                                    })?;
                                }

                                let state =
                                    diesel_async::RunQueryDsl::first::<
                                        CostAnalysisProjectionStateRowDb,
                                    >(
                                        cost_analysis_projection_state::table
                                            .filter(
                                                cost_analysis_projection_state::dsl::id.eq(1_i16),
                                            )
                                            .select(CostAnalysisProjectionStateRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map(CostAnalysisProjectionStateRowDb::from_db)
                                    .map_err(|source| {
                                        db_error("load guarded cost analysis state", source)
                                    })?;
                                if !authorize_projection_write(
                                    &state,
                                    parent.projection_epoch,
                                    authorization,
                                )? {
                                    return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                }

                                let existing_parent =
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
                                        db_error("load existing cost analysis parent", source)
                                    })?
                                    .map(CostAnalysisRequestProjectionRowDb::from_db);
                                let existing_measure =
                                    diesel_async::RunQueryDsl::first::<
                                        CostAnalysisMeasureProjectionRowDb,
                                    >(
                                        cost_analysis_measure_projection::table
                                            .filter(
                                                cost_analysis_measure_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            )
                                            .select(
                                                CostAnalysisMeasureProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|source| {
                                        db_error("load existing cost analysis measure", source)
                                    })?
                                    .map(CostAnalysisMeasureProjectionRowDb::from_db);

                                let outcome = match (&existing_parent, &existing_measure) {
                                    (None, None) => ProjectionWriteOutcome::Inserted,
                                    (Some(existing), Some(existing_measure))
                                        if existing.projection_epoch
                                            > parent.projection_epoch =>
                                    {
                                        return Ok(ProjectionWriteOutcome::SkippedStaleEpoch);
                                    }
                                    (Some(existing), Some(existing_measure))
                                        if existing.projection_epoch
                                                == parent.projection_epoch
                                            && existing.source_presence_mask
                                                == parent.source_presence_mask
                                            && existing.source_fingerprint
                                                == parent.source_fingerprint =>
                                    {
                                        let mut comparable = parent.clone();
                                        comparable.projected_at = existing.projected_at;
                                        if comparable == *existing
                                            && *existing_measure == measure
                                        {
                                            return Ok(ProjectionWriteOutcome::NoOp);
                                        }
                                        if !authorization.permits_repair() {
                                            return Err(integrity(format!(
                                                "cost analysis projection {} has corrupt parent or measure content",
                                                parent.request_record_id
                                            )));
                                        }
                                        ProjectionWriteOutcome::Replaced
                                    }
                                    (Some(existing), Some(_))
                                        if existing.projection_epoch
                                                == parent.projection_epoch
                                            && !authorization.permits_repair() =>
                                    {
                                        return Err(integrity(format!(
                                            "cost analysis projection {} source mask or fingerprint conflicts",
                                            parent.request_record_id
                                        )));
                                    }
                                    (Some(_), Some(_)) if authorization.permits_repair() => {
                                        ProjectionWriteOutcome::Replaced
                                    }
                                    (None, Some(_)) | (Some(_), None)
                                        if authorization.permits_repair() =>
                                    {
                                        ProjectionWriteOutcome::Replaced
                                    }
                                    (None, Some(_)) | (Some(_), None) => {
                                        return Err(integrity(format!(
                                            "cost analysis projection {} has an incomplete parent/measure pair",
                                            parent.request_record_id
                                        )));
                                    }
                                    (Some(_), Some(_)) => {
                                        return Err(integrity(format!(
                                            "cost analysis projection {} belongs to another generation",
                                            parent.request_record_id
                                        )));
                                    }
                                };

                                if existing_parent.is_some() {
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
                                        db_error("delete repaired cost analysis parent", source)
                                    })?;
                                } else if existing_measure.is_some() {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::delete(
                                            cost_analysis_measure_projection::table.filter(
                                                cost_analysis_measure_projection::dsl::request_record_id
                                                    .eq(parent.request_record_id),
                                            ),
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("delete orphan cost analysis measure", source)
                                    })?;
                                }

                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_analysis_request_projection::table)
                                        .values(CostAnalysisRequestProjectionRowDb::to_db(&parent)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert cost analysis parent", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "cost analysis parent insert affected no row",
                                    ));
                                }
                                #[cfg(any(test, feature = "test-support"))]
                                {
                                    let mut request_record_id =
                                        FAIL_WRITE_AFTER_PARENT_REQUEST_ID
                                            .lock()
                                            .expect("cost analysis write failpoint mutex should not be poisoned");
                                    if *request_record_id == Some(parent.request_record_id) {
                                        *request_record_id = None;
                                        return Err(integrity(
                                            "injected cost analysis parent/measure write failure",
                                        ));
                                    }
                                }
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_analysis_measure_projection::table)
                                        .values(
                                            CostAnalysisMeasureProjectionRowDb::to_db(&measure),
                                        ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("insert cost analysis measure", source)
                                })?;
                                if affected != 1 {
                                    return Err(integrity(
                                        "cost analysis measure insert affected no row",
                                    ));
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

fn authorize_projection_write(
    state: &CostAnalysisProjectionStateRow,
    projection_epoch: i64,
    authorization: ProjectionWriteAuthorization,
) -> Result<bool, CostAnalysisRepositoryError> {
    match authorization {
        ProjectionWriteAuthorization::Ready | ProjectionWriteAuthorization::ReadyRepair => {
            Ok(state.mode == "READY" && state.active_epoch == projection_epoch)
        }
        ProjectionWriteAuthorization::Rebuild(owner) => {
            if state.mode != "REBUILDING"
                || state.active_epoch != owner.active_epoch
                || state.last_rebuild_started_at != Some(owner.started_at)
                || projection_epoch != owner.active_epoch
            {
                return Err(integrity("cost analysis rebuild owner or epoch is stale"));
            }
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(epoch: i64, mode: &str, started_at: Option<i64>) -> CostAnalysisProjectionStateRow {
        CostAnalysisProjectionStateRow {
            id: 1,
            active_epoch: epoch,
            mode: mode.into(),
            health: if mode == "READY" {
                "HEALTHY".into()
            } else {
                "DEGRADED".into()
            },
            rolling_audit_cursor_request_record_id: None,
            source_watermark_at: None,
            projected_watermark_at: None,
            last_success_at: None,
            last_reconciliation_at: None,
            last_rebuild_started_at: started_at,
            last_rebuild_completed_at: None,
            last_observed_pending: 0,
            last_observed_scanned: 0,
            last_observed_repaired: 0,
            last_observed_failed: 0,
            consecutive_failures: 0,
            last_safe_error_code: None,
            updated_at: started_at.unwrap_or(0),
        }
    }

    #[test]
    fn old_ready_writer_cannot_cross_rebuild_generation() {
        assert!(
            authorize_projection_write(
                &state(1, "READY", None),
                1,
                ProjectionWriteAuthorization::Ready,
            )
            .unwrap()
        );
        assert!(
            !authorize_projection_write(
                &state(2, "REBUILDING", Some(20)),
                1,
                ProjectionWriteAuthorization::Ready,
            )
            .unwrap()
        );
    }

    #[test]
    fn rebuild_batch_requires_the_current_owner_and_epoch() {
        let rebuilding = state(2, "REBUILDING", Some(20));
        assert!(
            authorize_projection_write(
                &rebuilding,
                2,
                ProjectionWriteAuthorization::Rebuild(CostAnalysisRebuildOwner {
                    active_epoch: 2,
                    started_at: 20,
                }),
            )
            .unwrap()
        );
        assert!(
            authorize_projection_write(
                &rebuilding,
                2,
                ProjectionWriteAuthorization::Rebuild(CostAnalysisRebuildOwner {
                    active_epoch: 2,
                    started_at: 19,
                }),
            )
            .is_err()
        );
        assert!(
            authorize_projection_write(
                &state(3, "REBUILDING", Some(30)),
                2,
                ProjectionWriteAuthorization::Rebuild(CostAnalysisRebuildOwner {
                    active_epoch: 2,
                    started_at: 20,
                }),
            )
            .is_err()
        );
    }
}
