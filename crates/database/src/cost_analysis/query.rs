use super::*;

macro_rules! begin_consistent_analysis_read {
    ($conn:expr, $backend:expr) => {
        if $backend == DatabaseBackendKind::Postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ"),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("set Cost Analysis repeatable read", source))?;
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query(format!(
                    "SELECT pg_advisory_xact_lock_shared({COST_ANALYSIS_REBUILD_GATE})"
                )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock Cost Analysis read generation", source))?;
        }
    };
}

macro_rules! load_ready_analysis_state {
    ($conn:expr) => {{
        let state = diesel_async::RunQueryDsl::first::<CostAnalysisProjectionStateRowDb>(
            cost_analysis_projection_state::table
                .filter(cost_analysis_projection_state::dsl::id.eq(1_i16))
                .select(CostAnalysisProjectionStateRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map(CostAnalysisProjectionStateRowDb::from_db)
        .map_err(|source| db_error("load Cost Analysis snapshot state", source))?;
        CostAnalysisRepository::ensure_readable_state(&state)?;
        state
    }};
}

macro_rules! load_analysis_measures {
    ($conn:expr, $request_record_ids:expr) => {{
        diesel_async::RunQueryDsl::load::<CostAnalysisMeasureProjectionRowDb>(
            cost_analysis_measure_projection::table
                .filter(
                    cost_analysis_measure_projection::dsl::request_record_id
                        .eq_any($request_record_ids),
                )
                .order(cost_analysis_measure_projection::dsl::request_record_id.asc())
                .select(CostAnalysisMeasureProjectionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load Cost Analysis measure batch", source))?
        .into_iter()
        .map(CostAnalysisMeasureProjectionRowDb::from_db)
        .collect::<Vec<_>>()
    }};
}

macro_rules! filtered_parent_query {
    ($active_epoch:expr, $range:expr, $filters:ident) => {{
        let mut query = cost_analysis_request_projection::table
            .into_boxed()
            .filter(cost_analysis_request_projection::dsl::projection_epoch.eq($active_epoch))
            .filter(cost_analysis_request_projection::dsl::cost_event_at.ge($range.start_time))
            .filter(cost_analysis_request_projection::dsl::cost_event_at.lt($range.end_time));
        apply_cost_analysis_filters!(query, $filters);
        query
    }};
}

impl CostAnalysisRepository {
    pub async fn load_projection_batch(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<BTreeMap<i64, StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
        if request_record_ids.len() > COST_ANALYSIS_SOURCE_BATCH_MAX {
            return Err(CostAnalysisRepositoryError::SourceBatchTooLarge);
        }
        if request_record_ids.iter().any(|id| *id <= 0) {
            return Err(CostAnalysisRepositoryError::InvalidRequestRecordId);
        }
        let ids = request_record_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows = database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let parents = diesel_async::RunQueryDsl::load::<
                                CostAnalysisRequestProjectionRowDb,
                            >(
                                cost_analysis_request_projection::table
                                    .filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq_any(&ids),
                                    )
                                    .order(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .asc(),
                                    )
                                    .select(CostAnalysisRequestProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| db_error("load Cost Analysis parent batch", source))?
                            .into_iter()
                            .map(CostAnalysisRequestProjectionRowDb::from_db)
                            .collect::<Vec<_>>();
                            let measures = load_analysis_measures!(conn, &ids);
                            assemble_projection_rows(parents, measures)
                        }
                    )
                })
            })
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.parent.request_record_id, row))
            .collect())
    }

    pub async fn count_filtered_projections(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        workload: DatabaseWorkload,
    ) -> Result<u64, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        let filters = filters.clone();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            begin_consistent_analysis_read!(conn, backend);
                            let state = load_ready_analysis_state!(conn);
                            if state.active_epoch != active_epoch {
                                return Err(CostAnalysisRepositoryError::ProjectionUnavailable);
                            }
                            let count = diesel_async::RunQueryDsl::get_result::<i64>(
                                filtered_parent_query!(active_epoch, range, filters).count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count Cost Analysis projections", source)
                            })?;
                            u64::try_from(count)
                                .map_err(|_| integrity("negative Cost Analysis projection count"))
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn scan_filtered_projections(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        cursor: Option<CostAnalysisProjectionCursor>,
        limit: usize,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisProjectionPage, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        if !(1..=COST_ANALYSIS_QUERY_BATCH_MAX).contains(&limit)
            || cursor
                .is_some_and(|cursor| cursor.cost_event_at < 0 || cursor.request_record_id <= 0)
        {
            return Err(integrity("invalid Cost Analysis projection page"));
        }
        let filters = filters.clone();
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
                                begin_consistent_analysis_read!(conn, backend);
                                let state = load_ready_analysis_state!(conn);
                                if state.active_epoch != active_epoch {
                                    return Err(CostAnalysisRepositoryError::ProjectionUnavailable);
                                }
                                let mut query =
                                    filtered_parent_query!(active_epoch, range, filters);
                                if let Some(cursor) = cursor {
                                    query = query.filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(cursor.cost_event_at)
                                            .or(
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .eq(cursor.cost_event_at)
                                                    .and(
                                                        cost_analysis_request_projection::dsl::request_record_id
                                                            .lt(cursor.request_record_id),
                                                    ),
                                            ),
                                    );
                                }
                                let fetch_limit = i64::try_from(limit.saturating_add(1))
                                    .map_err(|_| integrity("invalid Cost Analysis page limit"))?;
                                let mut parents = diesel_async::RunQueryDsl::load::<
                                    CostAnalysisRequestProjectionRowDb,
                                >(
                                    query
                                        .order((
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .desc(),
                                            cost_analysis_request_projection::dsl::request_record_id
                                                .desc(),
                                        ))
                                        .limit(fetch_limit)
                                        .select(
                                            CostAnalysisRequestProjectionRowDb::as_select(),
                                        ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("scan Cost Analysis parent page", source)
                                })?
                                .into_iter()
                                .map(CostAnalysisRequestProjectionRowDb::from_db)
                                .collect::<Vec<_>>();
                                let has_more = parents.len() > limit;
                                parents.truncate(limit);
                                let ids = parents
                                    .iter()
                                    .map(|parent| parent.request_record_id)
                                    .collect::<Vec<_>>();
                                let measures = load_analysis_measures!(conn, &ids);
                                let rows = assemble_projection_rows(parents, measures)?;
                                let next_cursor = has_more
                                    .then(|| rows.last())
                                    .flatten()
                                    .map(|row| CostAnalysisProjectionCursor {
                                        cost_event_at: row.parent.cost_event_at,
                                        request_record_id: row.parent.request_record_id,
                                    });
                                Ok(CostAnalysisProjectionPage {
                                    state,
                                    rows,
                                    next_cursor,
                                })
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    pub async fn stream_filtered_projection_snapshot(
        database: &DatabaseRuntime,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        maximum: u64,
        sender: tokio::sync::mpsc::Sender<CostAnalysisProjectionSnapshotEvent>,
        workload: DatabaseWorkload,
    ) -> Result<(), CostAnalysisRepositoryError> {
        validate_analysis_query(1, range, filters)?;
        if maximum == 0 || maximum > i64::MAX as u64 {
            return Err(integrity("invalid Cost Analysis snapshot limit"));
        }
        let filters = filters.clone();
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
                                begin_consistent_analysis_read!(conn, backend);
                                let state = load_ready_analysis_state!(conn);
                                let count = diesel_async::RunQueryDsl::get_result::<i64>(
                                    filtered_parent_query!(state.active_epoch, range, filters)
                                        .count(),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("count Cost Analysis snapshot", source)
                                })?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative Cost Analysis snapshot count")
                                })?;
                                if count > maximum {
                                    return Err(
                                        CostAnalysisRepositoryError::QueryScopeTooLarge { count },
                                    );
                                }
                                sender
                                    .send(CostAnalysisProjectionSnapshotEvent::Start {
                                        state: state.clone(),
                                        count,
                                    })
                                    .await
                                    .map_err(|_| {
                                        CostAnalysisRepositoryError::SnapshotConsumerClosed
                                    })?;

                                let mut cursor = None;
                                loop {
                                    let mut query = filtered_parent_query!(
                                        state.active_epoch,
                                        range,
                                        filters
                                    );
                                    if let Some((cost_event_at, request_record_id)) = cursor {
                                        query = query.filter(
                                            diesel::BoolExpressionMethods::or(
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .gt(cost_event_at),
                                                diesel::BoolExpressionMethods::and(
                                                    cost_analysis_request_projection::dsl::cost_event_at
                                                        .eq(cost_event_at),
                                                    cost_analysis_request_projection::dsl::request_record_id
                                                        .gt(request_record_id),
                                                ),
                                            ),
                                        );
                                    }
                                    let parents = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisRequestProjectionRowDb,
                                    >(
                                        query
                                            .order((
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .asc(),
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .asc(),
                                            ))
                                            .limit(COST_ANALYSIS_QUERY_BATCH_MAX as i64)
                                            .select(
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                            ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("scan Cost Analysis snapshot parents", source)
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisRequestProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    if parents.is_empty() {
                                        break;
                                    }
                                    let last = parents
                                        .last()
                                        .ok_or_else(|| integrity("missing snapshot cursor"))?;
                                    cursor =
                                        Some((last.cost_event_at, last.request_record_id));
                                    let ids = parents
                                        .iter()
                                        .map(|parent| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let measures = load_analysis_measures!(conn, &ids);
                                    let rows = assemble_projection_rows(parents, measures)?;
                                    sender
                                        .send(CostAnalysisProjectionSnapshotEvent::Batch(rows))
                                        .await
                                        .map_err(|_| {
                                            CostAnalysisRepositoryError::SnapshotConsumerClosed
                                        })?;
                                }
                                Ok(())
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    pub async fn load_export_snapshot(
        database: &DatabaseRuntime,
        active_epoch: i64,
        range: CostAnalysisTimeRange,
        filters: &CostAnalysisFilter,
        maximum: u64,
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisExportSnapshot, CostAnalysisRepositoryError> {
        validate_analysis_query(active_epoch, range, filters)?;
        if maximum == 0 || maximum > i64::MAX as u64 {
            return Err(integrity("invalid Cost Analysis export limit"));
        }
        let filters = filters.clone();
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
                                begin_consistent_analysis_read!(conn, backend);
                                let state = load_ready_analysis_state!(conn);
                                if state.active_epoch != active_epoch {
                                    return Err(CostAnalysisRepositoryError::ProjectionUnavailable);
                                }
                                let count = diesel_async::RunQueryDsl::get_result::<i64>(
                                    filtered_parent_query!(active_epoch, range, filters).count(),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("count Cost Analysis export", source))?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative Cost Analysis export count")
                                })?;
                                if count > maximum {
                                    return Err(CostAnalysisRepositoryError::ExportScopeTooLarge {
                                        count,
                                    });
                                }
                                let parents = diesel_async::RunQueryDsl::load::<
                                    CostAnalysisRequestProjectionRowDb,
                                >(
                                    filtered_parent_query!(active_epoch, range, filters)
                                        .order((
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .asc(),
                                            cost_analysis_request_projection::dsl::request_record_id
                                                .asc(),
                                        ))
                                        .select(
                                            CostAnalysisRequestProjectionRowDb::as_select(),
                                        ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load Cost Analysis export parents", source)
                                })?
                                .into_iter()
                                .map(CostAnalysisRequestProjectionRowDb::from_db)
                                .collect::<Vec<_>>();
                                let mut rows = Vec::with_capacity(parents.len());
                                for parents in parents.chunks(COST_ANALYSIS_QUERY_BATCH_MAX) {
                                    let ids = parents
                                        .iter()
                                        .map(|parent| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let measures = load_analysis_measures!(conn, &ids);
                                    rows.extend(assemble_projection_rows(
                                        parents.to_vec(),
                                        measures,
                                    )?);
                                }
                                Ok(CostAnalysisExportSnapshot { state, rows })
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }

    pub async fn load_live_entities(
        database: &DatabaseRuntime,
        rows: &[StoredCostAnalysisProjection],
        workload: DatabaseWorkload,
    ) -> Result<CostAnalysisLiveEntities, CostAnalysisRepositoryError> {
        let provider_ids = positive_ids(rows.iter().filter_map(|row| row.parent.provider_id))?;
        let model_ids = positive_ids(rows.iter().filter_map(|row| row.parent.model_id))?;
        let logical_model_ids =
            positive_ids(rows.iter().filter_map(|row| row.parent.logical_model_id))?;
        let source_ids = positive_ids(rows.iter().filter_map(|row| row.parent.source_id))?;
        let mut rate_card_ids = BTreeSet::new();
        for row in rows {
            let schema_version = u32::try_from(row.measure.detail_schema_version)
                .map_err(|_| integrity("negative Cost Analysis detail schema"))?;
            let digest = ContentDigest::try_from_slice(&row.measure.detail_sha256)
                .map_err(|_| integrity("invalid Cost Analysis detail digest"))?;
            let detail = decode_cost_analysis_measure_detail(
                schema_version,
                &row.measure.detail_payload,
                digest,
            )
            .map_err(|error| integrity(error.to_string()))?;
            if let Some(id) = detail
                .local_context
                .and_then(|context| context.rate_card_id)
            {
                rate_card_ids.insert(id);
            }
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let provider_ids = diesel_async::RunQueryDsl::load::<i64>(
                            provider::table
                                .filter(provider::dsl::id.eq_any(&provider_ids))
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(provider::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live Providers", source))?
                        .into_iter()
                        .collect();
                        let model_ids = diesel_async::RunQueryDsl::load::<i64>(
                            model::table
                                .filter(model::dsl::id.eq_any(&model_ids))
                                .filter(model::dsl::deleted_at.is_null())
                                .select(model::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live Models", source))?
                        .into_iter()
                        .collect();
                        let logical_model_ids = diesel_async::RunQueryDsl::load::<i64>(
                            logical_model::table
                                .filter(logical_model::dsl::id.eq_any(&logical_model_ids))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(logical_model::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live Logical Models", source))?
                        .into_iter()
                        .collect();
                        let source_provider_ids = diesel_async::RunQueryDsl::load::<(i64, i64)>(
                            upstream_source::table
                                .filter(upstream_source::dsl::id.eq_any(&source_ids))
                                .filter(upstream_source::dsl::deleted_at.is_null())
                                .select((
                                    upstream_source::dsl::id,
                                    upstream_source::dsl::provider_id,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live Sources", source))?
                        .into_iter()
                        .collect();
                        let rate_card_ids = diesel_async::RunQueryDsl::load::<i64>(
                            rate_card::table
                                .filter(rate_card::dsl::id.eq_any(&rate_card_ids))
                                .select(rate_card::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load live Rate Cards", source))?
                        .into_iter()
                        .collect();
                        Ok(CostAnalysisLiveEntities {
                            provider_ids,
                            model_ids,
                            logical_model_ids,
                            source_provider_ids,
                            rate_card_ids,
                        })
                    })
                })
            })
            .await
    }

    pub async fn load_live_logical_model_ids(
        database: &DatabaseRuntime,
        logical_model_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<BTreeSet<i64>, CostAnalysisRepositoryError> {
        let ids = positive_ids(logical_model_ids.iter().copied())?;
        if ids.is_empty() {
            return Ok(BTreeSet::new());
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<i64>(
                            logical_model::table
                                .filter(logical_model::dsl::id.eq_any(&ids))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(logical_model::dsl::id),
                            &mut **conn,
                        )
                        .await
                        .map(|ids| ids.into_iter().collect())
                        .map_err(|source| db_error("load live Logical Model ids", source))
                    })
                })
            })
            .await
    }
}

fn assemble_projection_rows(
    parents: Vec<CostAnalysisRequestProjectionRow>,
    measures: Vec<CostAnalysisMeasureProjectionRow>,
) -> Result<Vec<StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
    let mut measures = measures
        .into_iter()
        .map(|measure| (measure.request_record_id, measure))
        .collect::<BTreeMap<_, _>>();
    let mut rows = Vec::with_capacity(parents.len());
    for parent in parents {
        let measure = measures.remove(&parent.request_record_id).ok_or_else(|| {
            integrity(format!(
                "Cost Analysis parent {} is missing its Measure",
                parent.request_record_id
            ))
        })?;
        rows.push(StoredCostAnalysisProjection { parent, measure });
    }
    if !measures.is_empty() {
        return Err(integrity(
            "orphan Cost Analysis Measure in projection batch",
        ));
    }
    Ok(rows)
}

fn positive_ids(
    values: impl Iterator<Item = i64>,
) -> Result<BTreeSet<i64>, CostAnalysisRepositoryError> {
    let values = values.collect::<BTreeSet<_>>();
    if values.iter().any(|value| *value <= 0) {
        return Err(integrity("invalid Cost Analysis entity identity"));
    }
    Ok(values)
}
