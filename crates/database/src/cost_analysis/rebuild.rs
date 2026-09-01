use super::*;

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
            || replacement.active_epoch != expected.active_epoch.checked_add(1).unwrap_or(0)
            || replacement.updated_at <= expected.updated_at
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
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query("SELECT pg_advisory_xact_lock(75250010)"),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("lock cost analysis rebuild", source))?;
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_analysis_projection_state::table
                                        .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                                        .filter(
                                            cost_analysis_projection_state::dsl::active_epoch
                                                .eq(expected.active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::mode
                                                .eq(&expected.mode),
                                        )
                                        .filter(
                                            cost_analysis_projection_state::dsl::updated_at
                                                .eq(expected.updated_at),
                                        ),
                                )
                                .set(CostAnalysisProjectionStateRowDb::to_db(&replacement)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("start cost analysis rebuild", source))?;
                            if affected == 0 {
                                return Ok(false);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(cost_analysis_request_projection::table),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("clear cost analysis projections", source)
                            })?;
                            Ok(true)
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
                CAST((SELECT COUNT(*) FROM cost_analysis_usage_projection u WHERE u.projection_epoch = {active_epoch}) AS BIGINT) AS usage_projection_count, \
                CAST((SELECT COUNT(*) FROM request_record r \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                    LEFT JOIN cost_analysis_usage_projection u ON u.request_record_id = p.request_record_id \
                    WHERE p.request_record_id IS NULL OR p.projection_epoch <> {active_epoch} \
                        OR u.request_record_id IS NULL OR u.projection_epoch <> {active_epoch}) AS BIGINT) AS inconsistent_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_usage_projection u \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = u.request_record_id \
                        AND p.projection_epoch = u.projection_epoch \
                    WHERE p.request_record_id IS NULL) AS BIGINT) AS orphan_usage_count, \
                CAST((SELECT COUNT(*) FROM cost_analysis_gap_projection g \
                    LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = g.request_record_id \
                        AND p.projection_epoch = g.projection_epoch \
                    WHERE p.request_record_id IS NULL) AS BIGINT) AS orphan_gap_count, \
                (SELECT MAX(CASE \
                    WHEN cf.created_at IS NOT NULL AND cf.created_at >= r.persisted_at \
                        AND (e.observed_at IS NULL OR cf.created_at >= e.observed_at) \
                        THEN cf.created_at \
                    WHEN e.observed_at IS NOT NULL AND e.observed_at >= r.persisted_at \
                        THEN e.observed_at \
                    ELSE r.persisted_at END) \
                 FROM request_record r \
                 LEFT JOIN cost_fact cf ON cf.request_record_id = r.record_id \
                 LEFT JOIN reported_cost_evidence e ON e.request_record_id = r.record_id) AS source_watermark_at, \
                (SELECT MAX(source_changed_at) FROM cost_analysis_request_projection WHERE projection_epoch = {active_epoch}) AS projected_watermark_at"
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
                            usage_projection_count: row.usage_projection_count,
                            inconsistent_count: row.inconsistent_count,
                            orphan_usage_count: row.orphan_usage_count,
                            orphan_gap_count: row.orphan_gap_count,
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
