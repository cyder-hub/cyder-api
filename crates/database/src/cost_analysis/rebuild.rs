use super::*;

macro_rules! lock_rebuild_gate {
    ($conn:expr, $backend:expr) => {
        if $backend == DatabaseBackendKind::Postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(format!(
                    "SELECT pg_advisory_xact_lock({COST_ANALYSIS_REBUILD_GATE})"
                )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock cost analysis rebuild gate", source))?;
        }
    };
}

macro_rules! acquire_sqlite_write_transaction {
    ($conn:expr) => {
        diesel_async::RunQueryDsl::execute(
            diesel::update(
                cost_analysis_projection_state::table
                    .filter(cost_analysis_projection_state::dsl::id.eq(0_i16)),
            )
            .set(
                cost_analysis_projection_state::dsl::updated_at
                    .eq(cost_analysis_projection_state::dsl::updated_at),
            ),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("acquire SQLite cost analysis rebuild transaction", source))?;
    };
}

impl CostAnalysisRepository {
    pub async fn list_request_record_ids_after(
        database: &DatabaseRuntime,
        after_request_record_id: i64,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<Vec<i64>, CostAnalysisRepositoryError> {
        if after_request_record_id < 0 || !(1..=COST_ANALYSIS_SOURCE_BATCH_MAX).contains(&limit) {
            return Err(integrity("invalid cost analysis rebuild scan"));
        }
        let limit = i64::try_from(limit).map_err(|_| integrity("invalid rebuild batch limit"))?;
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<i64>(
                            request_record::table
                                .filter(request_record::dsl::record_id.gt(after_request_record_id))
                                .order(request_record::dsl::record_id.asc())
                                .limit(limit)
                                .select(request_record::dsl::record_id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("scan RequestRecords for rebuild", source))
                    })
                })
            })
            .await
    }

    pub async fn begin_rebuild(
        database: &DatabaseRuntime,
        expected: &CostAnalysisProjectionStateRow,
        replacement: &CostAnalysisProjectionStateRow,
        workload: DatabaseWorkload,
    ) -> Result<bool, CostAnalysisRepositoryError> {
        validate_state(replacement)?;
        if replacement.mode != "REBUILDING"
            || replacement.health != "DEGRADED"
            || replacement.active_epoch != expected.active_epoch.checked_add(1).unwrap_or(0)
            || replacement.updated_at <= expected.updated_at
            || replacement.last_rebuild_started_at != Some(replacement.updated_at)
        {
            return Err(integrity("invalid cost analysis rebuild transition"));
        }
        let expected = expected.clone();
        let replacement = replacement.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_rebuild_gate!(conn, backend);
                            if backend == DatabaseBackendKind::Sqlite {
                                acquire_sqlite_write_transaction!(conn);
                            }
                            let current = diesel_async::RunQueryDsl::first::<
                                CostAnalysisProjectionStateRowDb,
                            >(
                                cost_analysis_projection_state::table
                                    .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                    .select(CostAnalysisProjectionStateRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map(CostAnalysisProjectionStateRowDb::from_db)
                            .map_err(|source| {
                                db_error("load state before cost analysis rebuild", source)
                            })?;
                            if current.active_epoch != expected.active_epoch
                                || current.mode != expected.mode
                                || current.updated_at != expected.updated_at
                            {
                                return Ok(false);
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_projection_state::table
                                        .filter(cost_analysis_projection_state::dsl::id.eq(1_i16)),
                                )
                                .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("start cost analysis rebuild", source))?;
                            if affected != 1 {
                                return Err(integrity(
                                    "cost analysis rebuild state update affected no row",
                                ));
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(cost_analysis_request_projection::table),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("clear cost analysis projection pair", source)
                            })?;
                            Ok(true)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn finish_rebuild(
        database: &DatabaseRuntime,
        owner: CostAnalysisRebuildOwner,
        replacement: &CostAnalysisProjectionStateRow,
        workload: DatabaseWorkload,
    ) -> Result<bool, CostAnalysisRepositoryError> {
        validate_state(replacement)?;
        if owner.active_epoch <= 0
            || owner.started_at < 0
            || replacement.active_epoch != owner.active_epoch
            || !matches!(replacement.mode.as_str(), "READY" | "REBUILD_FAILED")
        {
            return Err(integrity("invalid cost analysis rebuild completion"));
        }
        let replacement = replacement.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_rebuild_gate!(conn, backend);
                            if backend == DatabaseBackendKind::Sqlite {
                                acquire_sqlite_write_transaction!(conn);
                            }
                            let current = diesel_async::RunQueryDsl::first::<
                                CostAnalysisProjectionStateRowDb,
                            >(
                                cost_analysis_projection_state::table
                                    .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                    .select(CostAnalysisProjectionStateRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map(CostAnalysisProjectionStateRowDb::from_db)
                            .map_err(|source| {
                                db_error("load owned cost analysis rebuild state", source)
                            })?;
                            if current.active_epoch != owner.active_epoch
                                || current.mode != "REBUILDING"
                                || current.last_rebuild_started_at != Some(owner.started_at)
                            {
                                return Ok(false);
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_projection_state::table
                                        .filter(cost_analysis_projection_state::dsl::id.eq(1_i16)),
                                )
                                .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("finish owned cost analysis rebuild", source)
                            })?;
                            Ok(affected == 1)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn validate_rebuild(
        database: &DatabaseRuntime,
        active_epoch: i64,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisRebuildValidation, CostAnalysisRepositoryError> {
        if active_epoch <= 0 {
            return Err(integrity("invalid cost analysis rebuild epoch"));
        }
        let sql = format!(
            "SELECT \
                CAST((SELECT COUNT(*) FROM request_record) AS BIGINT) AS source_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_request_projection p WHERE p.projection_epoch = {active_epoch}) AS BIGINT) AS projection_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_measure_projection) AS BIGINT) AS measure_projection_count, \
                CAST((SELECT COUNT(*) FROM request_record r \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                    LEFT JOIN cost_analysis_measure_projection m ON m.request_record_id = p.request_record_id \
                    WHERE p.request_record_id IS NULL OR p.projection_epoch <> {active_epoch} \
                        OR m.request_record_id IS NULL) AS BIGINT) AS inconsistent_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_measure_projection m \
                    LEFT JOIN cost_analysis_request_projection p \
                        ON p.request_record_id = m.request_record_id \
                    WHERE p.request_record_id IS NULL) AS BIGINT) AS orphan_measure_count, \
                (SELECT MAX(persisted_at) FROM request_record) AS source_watermark_at, \
                (SELECT MAX(source_changed_at) FROM cost_analysis_request_projection \
                    WHERE projection_epoch = {active_epoch}) AS projected_watermark_at"
        );
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::get_result::<RebuildValidationRow>(
                            diesel::sql_query(sql),
                            &mut **conn,
                        )
                        .await
                        .map(|row| CostAnalysisRebuildValidation {
                            source_count: row.source_count,
                            projection_count: row.projection_count,
                            measure_projection_count: row.measure_projection_count,
                            inconsistent_count: row.inconsistent_count,
                            orphan_measure_count: row.orphan_measure_count,
                            source_watermark_at: row.source_watermark_at,
                            projected_watermark_at: row.projected_watermark_at,
                        })
                        .map_err(|source| db_error("validate cost analysis rebuild", source))
                    })
                })
            })
            .await
    }
}
