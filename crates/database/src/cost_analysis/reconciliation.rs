use super::*;

impl CostAnalysisRepository {
    pub async fn scan_reconciliation_candidates(
        database: &DatabaseRuntime,
        start_time: i64,
        end_time: i64,
        persisted_before_or_at: i64,
        active_epoch: i64,
        rolling_cursor_request_record_id: Option<i64>,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisReconciliationScan, CostAnalysisRepositoryError> {
        if start_time < 0
            || end_time <= start_time
            || persisted_before_or_at < 0
            || active_epoch <= 0
            || !(1..=COST_ANALYSIS_SOURCE_BATCH_MAX).contains(&limit)
            || rolling_cursor_request_record_id.is_some_and(|cursor| cursor <= 0)
        {
            return Err(integrity("invalid cost analysis reconciliation scan"));
        }
        let dirty_predicate = format!(
            "(p.request_record_id IS NULL OR p.projection_epoch <> {active_epoch} \
             OR u.request_record_id IS NULL OR u.projection_epoch <> {active_epoch})"
        );
        let range_predicate = format!(
            "r.received_at >= {start_time} AND r.received_at < {end_time} \
             AND r.persisted_at <= {persisted_before_or_at}"
        );
        let dirty_sql = format!(
            "SELECT r.record_id AS request_record_id FROM request_record r \
             LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
             LEFT JOIN cost_analysis_usage_projection u ON u.request_record_id = p.request_record_id \
             WHERE {range_predicate} AND {dirty_predicate} \
             ORDER BY r.record_id ASC LIMIT {limit}"
        );
        let summary_sql = format!(
            "SELECT CAST(COALESCE(SUM(CASE WHEN {dirty_predicate} THEN 1 ELSE 0 END), 0) AS BIGINT) AS pending_count, \
                    MAX(CASE \
                        WHEN cf.created_at IS NOT NULL AND cf.created_at >= r.persisted_at \
                            AND (e.observed_at IS NULL OR cf.created_at >= e.observed_at) \
                            THEN cf.created_at \
                        WHEN e.observed_at IS NOT NULL AND e.observed_at >= r.persisted_at \
                            THEN e.observed_at \
                        ELSE r.persisted_at END) AS source_watermark_at, \
                    MAX(CASE WHEN p.projection_epoch = {active_epoch} THEN p.source_changed_at ELSE NULL END) AS projected_watermark_at \
             FROM request_record r \
             LEFT JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
             LEFT JOIN cost_analysis_usage_projection u ON u.request_record_id = p.request_record_id \
             LEFT JOIN cost_fact cf ON cf.request_record_id = r.record_id \
             LEFT JOIN reported_cost_evidence e ON e.request_record_id = r.record_id \
             WHERE {range_predicate}"
        );
        let audit_predicate = format!(
            "p.request_record_id IS NOT NULL AND p.projection_epoch = {active_epoch} \
             AND u.request_record_id IS NOT NULL AND u.projection_epoch = {active_epoch}"
        );
        let cursor = rolling_cursor_request_record_id.unwrap_or(0);
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let dirty = diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                            diesel::sql_query(dirty_sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("scan dirty cost analysis projections", source))?;
                        let summary = diesel_async::RunQueryDsl::get_result::<ReconciliationSummaryRow>(
                            diesel::sql_query(summary_sql),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("summarize cost analysis reconciliation", source))?;
                        let mut request_record_ids = dirty
                            .into_iter()
                            .map(|row| row.request_record_id)
                            .collect::<Vec<_>>();
                        let audit_capacity = limit.saturating_sub(request_record_ids.len());
                        let mut audited = Vec::new();
                        let mut rolling_audit_wrapped = false;
                        if audit_capacity > 0 {
                            let after_cursor_sql = format!(
                                "SELECT r.record_id AS request_record_id FROM request_record r \
                                 INNER JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                                 INNER JOIN cost_analysis_usage_projection u ON u.request_record_id = p.request_record_id \
                                 WHERE {range_predicate} AND {audit_predicate} AND r.record_id > {cursor} \
                                 ORDER BY r.record_id ASC LIMIT {audit_capacity}"
                            );
                            audited = diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                                diesel::sql_query(after_cursor_sql),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("scan cost analysis rolling audit", source))?
                            .into_iter()
                            .map(|row| row.request_record_id)
                            .collect();
                            if audited.len() < audit_capacity && cursor > 0 {
                                rolling_audit_wrapped = true;
                                let wrap_capacity = audit_capacity - audited.len();
                                let wrap_sql = format!(
                                    "SELECT r.record_id AS request_record_id FROM request_record r \
                                     INNER JOIN cost_analysis_request_projection p ON p.request_record_id = r.record_id \
                                     INNER JOIN cost_analysis_usage_projection u ON u.request_record_id = p.request_record_id \
                                     WHERE {range_predicate} AND {audit_predicate} AND r.record_id <= {cursor} \
                                     ORDER BY r.record_id ASC LIMIT {wrap_capacity}"
                                );
                                audited.extend(
                                    diesel_async::RunQueryDsl::load::<ReconciliationCandidateRow>(
                                        diesel::sql_query(wrap_sql),
                                        &mut **conn,
                                    )
                                    .await
                                    .map_err(|source| db_error("wrap cost analysis rolling audit", source))?
                                    .into_iter()
                                    .map(|row| row.request_record_id),
                                );
                            }
                        }
                        let next_rolling_cursor_request_record_id = audited.last().copied();
                        request_record_ids.extend(audited);
                        request_record_ids.sort_unstable();
                        request_record_ids.dedup();
                        request_record_ids.truncate(limit);
                        Ok(CostAnalysisReconciliationScan {
                            request_record_ids,
                            pending_count: summary.pending_count,
                            source_watermark_at: summary.source_watermark_at,
                            projected_watermark_at: summary.projected_watermark_at,
                            next_rolling_cursor_request_record_id,
                            rolling_audit_wrapped,
                        })
                    })
                })
            })
            .await
    }
}
