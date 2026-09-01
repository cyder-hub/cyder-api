use super::*;

impl CostAnalysisRepository {
    pub async fn load_projection_batch(
        database: &DatabaseRuntime,
        request_record_ids: &[i64],
        workload: DatabaseWorkload,
    ) -> Result<BTreeMap<i64, StoredCostAnalysisProjection>, CostAnalysisRepositoryError> {
        if request_record_ids.len() > COST_ANALYSIS_SOURCE_BATCH_MAX {
            return Err(CostAnalysisRepositoryError::SourceBatchTooLarge);
        }
        if request_record_ids.iter().any(|request_id| *request_id <= 0) {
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
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let projections = diesel_async::RunQueryDsl::load::<(
                                CostAnalysisRequestProjectionRowDb,
                                CostAnalysisUsageProjectionRowDb,
                            )>(
                                cost_analysis_request_projection::table
                                    .inner_join(cost_analysis_usage_projection::table.on(
                                        cost_analysis_usage_projection::dsl::request_record_id
                                            .eq(cost_analysis_request_projection::dsl::request_record_id)
                                            .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                                cost_analysis_request_projection::dsl::projection_epoch,
                                            )),
                                    ))
                                    .filter(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .eq_any(&ids),
                                    )
                                    .order(
                                        cost_analysis_request_projection::dsl::request_record_id
                                            .asc(),
                                    )
                                    .select((
                                        CostAnalysisRequestProjectionRowDb::as_select(),
                                        CostAnalysisUsageProjectionRowDb::as_select(),
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load cost analysis projection batch", source)
                            })?
                            .into_iter()
                            .map(|(parent, usage)| {
                                (
                                    CostAnalysisRequestProjectionRowDb::from_db(parent),
                                    CostAnalysisUsageProjectionRowDb::from_db(usage),
                                )
                            })
                            .collect::<Vec<_>>();
                            let gaps = diesel_async::RunQueryDsl::load::<
                                CostAnalysisGapProjectionRowDb,
                            >(
                                cost_analysis_gap_projection::table
                                    .filter(
                                        cost_analysis_gap_projection::dsl::request_record_id
                                            .eq_any(&ids),
                                    )
                                    .order((
                                        cost_analysis_gap_projection::dsl::request_record_id.asc(),
                                        cost_analysis_gap_projection::dsl::ordinal.asc(),
                                    ))
                                    .select(CostAnalysisGapProjectionRowDb::as_select()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load cost analysis gap projection batch", source)
                            })?
                            .into_iter()
                            .map(CostAnalysisGapProjectionRowDb::from_db)
                            .collect::<Vec<_>>();
                            let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                            for gap in gaps {
                                gaps_by_request
                                    .entry(gap.request_record_id)
                                    .or_default()
                                    .push(gap);
                            }
                            Ok(projections
                                .into_iter()
                                .map(|(parent, usage)| {
                                    let request_record_id = parent.request_record_id;
                                    let gaps = gaps_by_request
                                        .remove(&request_record_id)
                                        .unwrap_or_default();
                                    (
                                        request_record_id,
                                        StoredCostAnalysisProjection {
                                            parent,
                                            usage,
                                            gaps,
                                        },
                                    )
                                })
                                .collect())
                        }
                    )
                })
            })
            .await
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
        let count = database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let mut query = cost_analysis_request_projection::table
                                .inner_join(cost_analysis_usage_projection::table.on(
                                    cost_analysis_usage_projection::dsl::request_record_id
                                        .eq(cost_analysis_request_projection::dsl::request_record_id)
                                        .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                            cost_analysis_request_projection::dsl::projection_epoch,
                                        )),
                                ))
                                .filter(
                                    cost_analysis_request_projection::dsl::projection_epoch
                                        .eq(active_epoch),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .ge(range.start_time),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .lt(range.end_time),
                                )
                                .into_boxed();
                            apply_cost_analysis_filters!(query, filters);
                            diesel_async::RunQueryDsl::first::<i64>(
                                query.select(diesel::dsl::count_star()),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("count filtered cost analysis projections", source)
                            })
                        }
                    )
                })
            })
            .await?;
        u64::try_from(count).map_err(|_| integrity("negative cost analysis projection count"))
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
            return Err(integrity("invalid cost analysis query page"));
        }
        let filters = filters.clone();
        let query_limit = i64::try_from(limit + 1)
            .map_err(|_| integrity("invalid cost analysis query page limit"))?;
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let mut query = cost_analysis_request_projection::table
                                .inner_join(cost_analysis_usage_projection::table.on(
                                    cost_analysis_usage_projection::dsl::request_record_id
                                        .eq(cost_analysis_request_projection::dsl::request_record_id)
                                        .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                            cost_analysis_request_projection::dsl::projection_epoch,
                                        )),
                                ))
                                .filter(
                                    cost_analysis_request_projection::dsl::projection_epoch
                                        .eq(active_epoch),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .ge(range.start_time),
                                )
                                .filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .lt(range.end_time),
                                )
                                .into_boxed();
                            apply_cost_analysis_filters!(query, filters);
                            if let Some(cursor) = cursor {
                                query = query.filter(
                                    cost_analysis_request_projection::dsl::cost_event_at
                                        .lt(cursor.cost_event_at)
                                        .or(cost_analysis_request_projection::dsl::cost_event_at
                                            .eq(cursor.cost_event_at)
                                            .and(cost_analysis_request_projection::dsl::request_record_id
                                                .lt(cursor.request_record_id))),
                                );
                            }
                            query = query.order((
                                cost_analysis_request_projection::dsl::cost_event_at.desc(),
                                cost_analysis_request_projection::dsl::request_record_id.desc(),
                            ));
                            let mut projections = diesel_async::RunQueryDsl::load::<(
                                CostAnalysisRequestProjectionRowDb,
                                CostAnalysisUsageProjectionRowDb,
                            )>(
                                query
                                    .limit(query_limit)
                                    .select((
                                        CostAnalysisRequestProjectionRowDb::as_select(),
                                        CostAnalysisUsageProjectionRowDb::as_select(),
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("scan filtered cost analysis projections", source)
                            })?
                            .into_iter()
                            .map(|(parent, usage)| {
                                (
                                    CostAnalysisRequestProjectionRowDb::from_db(parent),
                                    CostAnalysisUsageProjectionRowDb::from_db(usage),
                                )
                            })
                            .collect::<Vec<_>>();
                            let has_more = projections.len() > limit;
                            if has_more {
                                projections.pop();
                            }
                            let next_cursor = has_more.then(|| {
                                let parent = &projections
                                    .last()
                                    .expect("a cost analysis page with more rows is non-empty")
                                    .0;
                                CostAnalysisProjectionCursor {
                                    cost_event_at: parent.cost_event_at,
                                    request_record_id: parent.request_record_id,
                                }
                            });
                            let ids = projections
                                .iter()
                                .map(|(parent, _)| parent.request_record_id)
                                .collect::<Vec<_>>();
                            let gaps = if ids.is_empty() {
                                Vec::new()
                            } else {
                                diesel_async::RunQueryDsl::load::<
                                    CostAnalysisGapProjectionRowDb,
                                >(
                                    cost_analysis_gap_projection::table
                                        .filter(
                                            cost_analysis_gap_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_gap_projection::dsl::request_record_id
                                                .eq_any(&ids),
                                        )
                                        .order((
                                            cost_analysis_gap_projection::dsl::request_record_id
                                                .asc(),
                                            cost_analysis_gap_projection::dsl::ordinal.asc(),
                                        ))
                                        .select(CostAnalysisGapProjectionRowDb::as_select()),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load filtered cost analysis gaps", source)
                                })?
                                .into_iter()
                                .map(CostAnalysisGapProjectionRowDb::from_db)
                                .collect::<Vec<_>>()
                            };
                            let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                            for gap in gaps {
                                gaps_by_request
                                    .entry(gap.request_record_id)
                                    .or_default()
                                    .push(gap);
                            }
                            let rows = projections
                                .into_iter()
                                .map(|(parent, usage)| {
                                    let request_record_id = parent.request_record_id;
                                    StoredCostAnalysisProjection {
                                        parent,
                                        usage,
                                        gaps: gaps_by_request
                                            .remove(&request_record_id)
                                            .unwrap_or_default(),
                                    }
                                })
                                .collect();
                            if !gaps_by_request.is_empty() {
                                return Err(integrity(
                                    "filtered cost analysis gaps reference a missing projection",
                                ));
                            }
                            Ok(CostAnalysisProjectionPage { rows, next_cursor })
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
        let provider_ids = rows
            .iter()
            .filter_map(|row| row.parent.provider_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let model_ids = rows
            .iter()
            .filter_map(|row| row.parent.model_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let logical_model_ids = rows
            .iter()
            .filter_map(|row| row.parent.logical_model_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let source_ids = rows
            .iter()
            .filter_map(|row| row.parent.source_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let rate_card_ids = rows
            .iter()
            .filter_map(|row| row.parent.rate_card_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut live_provider_ids = BTreeSet::new();
                        for chunk in provider_ids.chunks(500) {
                            live_provider_ids.extend(
                                diesel_async::RunQueryDsl::load::<i64>(
                                    provider::table
                                        .filter(provider::dsl::id.eq_any(chunk))
                                        .filter(provider::dsl::deleted_at.is_null())
                                        .select(provider::dsl::id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis providers", source)
                                })?,
                            );
                        }
                        let mut live_model_ids = BTreeSet::new();
                        for chunk in model_ids.chunks(500) {
                            live_model_ids.extend(
                                diesel_async::RunQueryDsl::load::<i64>(
                                    model::table
                                        .inner_join(
                                            provider::table
                                                .on(provider::dsl::id.eq(model::dsl::provider_id)),
                                        )
                                        .filter(model::dsl::id.eq_any(chunk))
                                        .filter(model::dsl::deleted_at.is_null())
                                        .filter(provider::dsl::deleted_at.is_null())
                                        .select(model::dsl::id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis models", source)
                                })?,
                            );
                        }
                        let mut live_logical_model_ids = BTreeSet::new();
                        for chunk in logical_model_ids.chunks(500) {
                            live_logical_model_ids.extend(
                                diesel_async::RunQueryDsl::load::<i64>(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(chunk))
                                        .filter(logical_model::dsl::deleted_at.is_null())
                                        .select(logical_model::dsl::id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis logical models", source)
                                })?,
                            );
                        }
                        let mut live_source_provider_ids = BTreeMap::new();
                        for chunk in source_ids.chunks(500) {
                            live_source_provider_ids.extend(
                                diesel_async::RunQueryDsl::load::<(i64, i64)>(
                                    upstream_source::table
                                        .inner_join(provider::table.on(
                                            provider::dsl::id.eq(upstream_source::dsl::provider_id),
                                        ))
                                        .filter(upstream_source::dsl::id.eq_any(chunk))
                                        .filter(upstream_source::dsl::deleted_at.is_null())
                                        .filter(provider::dsl::deleted_at.is_null())
                                        .select((
                                            upstream_source::dsl::id,
                                            upstream_source::dsl::provider_id,
                                        )),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis sources", source)
                                })?,
                            );
                        }
                        let mut live_rate_card_ids = BTreeSet::new();
                        for chunk in rate_card_ids.chunks(500) {
                            live_rate_card_ids.extend(
                                diesel_async::RunQueryDsl::load::<i64>(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq_any(chunk))
                                        .select(rate_card::dsl::id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis rate cards", source)
                                })?,
                            );
                        }
                        Ok(CostAnalysisLiveEntities {
                            provider_ids: live_provider_ids,
                            model_ids: live_model_ids,
                            logical_model_ids: live_logical_model_ids,
                            source_provider_ids: live_source_provider_ids,
                            rate_card_ids: live_rate_card_ids,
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
        if logical_model_ids.iter().any(|id| *id <= 0) {
            return Err(integrity("invalid cost analysis logical model id"));
        }
        let logical_model_ids = logical_model_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if logical_model_ids.is_empty() {
            return Ok(BTreeSet::new());
        }
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(source_postgres_models, source_sqlite_models),
                        {
                            let mut live_ids = BTreeSet::new();
                            for chunk in logical_model_ids.chunks(500) {
                                let rows = diesel_async::RunQueryDsl::load::<i64>(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(chunk))
                                        .filter(logical_model::dsl::deleted_at.is_null())
                                        .select(logical_model::dsl::id),
                                    &mut **conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("load live cost analysis logical model ids", source)
                                })?;
                                live_ids.extend(rows);
                            }
                            Ok(live_ids)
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
            return Err(integrity("invalid cost analysis snapshot limit"));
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
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(
                                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("set cost analysis query snapshot", source)
                                    })?;
                                }
                                let state = diesel_async::RunQueryDsl::first::<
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
                                    db_error("load cost analysis query state", source)
                                })?;
                                validate_state(&state)?;
                                if state.mode != "READY" {
                                    return Err(
                                        CostAnalysisRepositoryError::ProjectionUnavailable,
                                    );
                                }
                                let active_epoch = state.active_epoch;
                                let mut count_query = cost_analysis_request_projection::table
                                    .inner_join(cost_analysis_usage_projection::table.on(
                                        cost_analysis_usage_projection::dsl::request_record_id
                                            .eq(cost_analysis_request_projection::dsl::request_record_id)
                                            .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                                cost_analysis_request_projection::dsl::projection_epoch,
                                            )),
                                    ))
                                    .filter(
                                        cost_analysis_request_projection::dsl::projection_epoch
                                            .eq(active_epoch),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .ge(range.start_time),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(range.end_time),
                                    )
                                    .into_boxed();
                                apply_cost_analysis_filters!(count_query, filters);
                                let count = diesel_async::RunQueryDsl::first::<i64>(
                                    count_query.select(diesel::dsl::count_star()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("count cost analysis query snapshot", source)
                                })?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative cost analysis query snapshot count")
                                })?;
                                if count > maximum {
                                    return Err(CostAnalysisRepositoryError::QueryScopeTooLarge {
                                        count,
                                    });
                                }
                                sender
                                    .send(CostAnalysisProjectionSnapshotEvent::Start {
                                        state,
                                        count,
                                    })
                                    .await
                                    .map_err(|_| {
                                        CostAnalysisRepositoryError::SnapshotConsumerClosed
                                    })?;

                                let mut scanned = 0_u64;
                                let mut cursor = None::<CostAnalysisProjectionCursor>;
                                loop {
                                    let mut query = cost_analysis_request_projection::table
                                        .inner_join(cost_analysis_usage_projection::table.on(
                                            cost_analysis_usage_projection::dsl::request_record_id
                                                .eq(cost_analysis_request_projection::dsl::request_record_id)
                                                .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                                    cost_analysis_request_projection::dsl::projection_epoch,
                                                )),
                                        ))
                                        .filter(
                                            cost_analysis_request_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .ge(range.start_time),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(range.end_time),
                                        )
                                        .into_boxed();
                                    apply_cost_analysis_filters!(query, filters);
                                    if let Some(cursor) = cursor {
                                        query = query.filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .gt(cursor.cost_event_at)
                                                .or(cost_analysis_request_projection::dsl::cost_event_at
                                                    .eq(cursor.cost_event_at)
                                                    .and(cost_analysis_request_projection::dsl::request_record_id
                                                        .gt(cursor.request_record_id))),
                                        );
                                    }
                                    let projections = diesel_async::RunQueryDsl::load::<(
                                        CostAnalysisRequestProjectionRowDb,
                                        CostAnalysisUsageProjectionRowDb,
                                    )>(
                                        query
                                            .order((
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .asc(),
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .asc(),
                                            ))
                                            .limit(COST_ANALYSIS_QUERY_BATCH_MAX as i64)
                                            .select((
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                                CostAnalysisUsageProjectionRowDb::as_select(),
                                            )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error(
                                            "load cost analysis query snapshot parents",
                                            source,
                                        )
                                    })?
                                    .into_iter()
                                    .map(|(parent, usage)| {
                                        (
                                            CostAnalysisRequestProjectionRowDb::from_db(parent),
                                            CostAnalysisUsageProjectionRowDb::from_db(usage),
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                    if projections.is_empty() {
                                        break;
                                    }
                                    let batch_len = projections.len();
                                    let last = &projections
                                        .last()
                                        .expect("non-empty query batch has a last projection")
                                        .0;
                                    cursor = Some(CostAnalysisProjectionCursor {
                                        cost_event_at: last.cost_event_at,
                                        request_record_id: last.request_record_id,
                                    });
                                    let ids = projections
                                        .iter()
                                        .map(|(parent, _)| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let gaps = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisGapProjectionRowDb,
                                    >(
                                        cost_analysis_gap_projection::table
                                            .filter(
                                                cost_analysis_gap_projection::dsl::projection_epoch
                                                    .eq(active_epoch),
                                            )
                                            .filter(
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .eq_any(&ids),
                                            )
                                            .order((
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .asc(),
                                                cost_analysis_gap_projection::dsl::ordinal.asc(),
                                            ))
                                            .select(CostAnalysisGapProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error(
                                            "load cost analysis query snapshot gaps",
                                            source,
                                        )
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisGapProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                                    for gap in gaps {
                                        gaps_by_request
                                            .entry(gap.request_record_id)
                                            .or_default()
                                            .push(gap);
                                    }
                                    let rows = projections
                                        .into_iter()
                                        .map(|(parent, usage)| {
                                            let request_record_id = parent.request_record_id;
                                            StoredCostAnalysisProjection {
                                                parent,
                                                usage,
                                                gaps: gaps_by_request
                                                    .remove(&request_record_id)
                                                    .unwrap_or_default(),
                                            }
                                        })
                                        .collect::<Vec<_>>();
                                    if !gaps_by_request.is_empty() {
                                        return Err(integrity(
                                            "query snapshot gap references a missing projection",
                                        ));
                                    }
                                    scanned = scanned
                                        .checked_add(u64::try_from(batch_len).unwrap_or(u64::MAX))
                                        .ok_or_else(|| {
                                            integrity("cost analysis query scan count overflow")
                                        })?;
                                    sender
                                        .send(CostAnalysisProjectionSnapshotEvent::Batch(rows))
                                        .await
                                        .map_err(|_| {
                                            CostAnalysisRepositoryError::SnapshotConsumerClosed
                                        })?;
                                    if batch_len < COST_ANALYSIS_QUERY_BATCH_MAX {
                                        break;
                                    }
                                }
                                if scanned != count {
                                    return Err(integrity(
                                        "cost analysis query snapshot count changed",
                                    ));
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
            return Err(integrity("invalid cost analysis export limit"));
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
                                if backend == DatabaseBackendKind::Postgres {
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(
                                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
                                        ),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("set cost analysis export snapshot", source)
                                    })?;
                                }
                                let (snapshot_epoch, snapshot_mode) =
                                    diesel_async::RunQueryDsl::first::<(i64, String)>(
                                        cost_analysis_projection_state::table
                                            .filter(
                                                cost_analysis_projection_state::dsl::id.eq(1_i16),
                                            )
                                            .select((
                                                cost_analysis_projection_state::dsl::active_epoch,
                                                cost_analysis_projection_state::dsl::mode,
                                            )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export state", source)
                                    })?;
                                if snapshot_epoch != active_epoch || snapshot_mode != "READY" {
                                    return Err(
                                        CostAnalysisRepositoryError::ProjectionUnavailable,
                                    );
                                }

                                let mut count_query = cost_analysis_request_projection::table
                                    .inner_join(cost_analysis_usage_projection::table.on(
                                        cost_analysis_usage_projection::dsl::request_record_id
                                            .eq(cost_analysis_request_projection::dsl::request_record_id)
                                            .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                                cost_analysis_request_projection::dsl::projection_epoch,
                                            )),
                                    ))
                                    .filter(
                                        cost_analysis_request_projection::dsl::projection_epoch
                                            .eq(active_epoch),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .ge(range.start_time),
                                    )
                                    .filter(
                                        cost_analysis_request_projection::dsl::cost_event_at
                                            .lt(range.end_time),
                                    )
                                    .into_boxed();
                                apply_cost_analysis_filters!(count_query, filters);
                                let count = diesel_async::RunQueryDsl::first::<i64>(
                                    count_query.select(diesel::dsl::count_star()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("count cost analysis export snapshot", source)
                                })?;
                                let count = u64::try_from(count).map_err(|_| {
                                    integrity("negative cost analysis export count")
                                })?;
                                if count > maximum {
                                    return Err(CostAnalysisRepositoryError::ExportScopeTooLarge {
                                        count,
                                    });
                                }

                                let capacity = usize::try_from(count).map_err(|_| {
                                    integrity("cost analysis export count is not addressable")
                                })?;
                                let mut rows = Vec::with_capacity(capacity);
                                let mut cursor = None::<CostAnalysisProjectionCursor>;
                                loop {
                                    let mut query = cost_analysis_request_projection::table
                                        .inner_join(cost_analysis_usage_projection::table.on(
                                            cost_analysis_usage_projection::dsl::request_record_id
                                                .eq(cost_analysis_request_projection::dsl::request_record_id)
                                                .and(cost_analysis_usage_projection::dsl::projection_epoch.eq(
                                                    cost_analysis_request_projection::dsl::projection_epoch,
                                                )),
                                        ))
                                        .filter(
                                            cost_analysis_request_projection::dsl::projection_epoch
                                                .eq(active_epoch),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .ge(range.start_time),
                                        )
                                        .filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(range.end_time),
                                        )
                                        .into_boxed();
                                    apply_cost_analysis_filters!(query, filters);
                                    if let Some(cursor) = cursor {
                                        query = query.filter(
                                            cost_analysis_request_projection::dsl::cost_event_at
                                                .lt(cursor.cost_event_at)
                                                .or(cost_analysis_request_projection::dsl::cost_event_at
                                                    .eq(cursor.cost_event_at)
                                                    .and(cost_analysis_request_projection::dsl::request_record_id
                                                        .lt(cursor.request_record_id))),
                                        );
                                    }
                                    let projections = diesel_async::RunQueryDsl::load::<(
                                        CostAnalysisRequestProjectionRowDb,
                                        CostAnalysisUsageProjectionRowDb,
                                    )>(
                                        query
                                            .order((
                                                cost_analysis_request_projection::dsl::cost_event_at
                                                    .desc(),
                                                cost_analysis_request_projection::dsl::request_record_id
                                                    .desc(),
                                            ))
                                            .limit(COST_ANALYSIS_QUERY_BATCH_MAX as i64)
                                            .select((
                                                CostAnalysisRequestProjectionRowDb::as_select(),
                                                CostAnalysisUsageProjectionRowDb::as_select(),
                                            )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export parents", source)
                                    })?
                                    .into_iter()
                                    .map(|(parent, usage)| {
                                        (
                                            CostAnalysisRequestProjectionRowDb::from_db(parent),
                                            CostAnalysisUsageProjectionRowDb::from_db(usage),
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                    if projections.is_empty() {
                                        break;
                                    }
                                    let last = &projections
                                        .last()
                                        .expect("non-empty export batch has a last parent")
                                        .0;
                                    cursor = Some(CostAnalysisProjectionCursor {
                                        cost_event_at: last.cost_event_at,
                                        request_record_id: last.request_record_id,
                                    });
                                    let batch_len = projections.len();
                                    let ids = projections
                                        .iter()
                                        .map(|(parent, _)| parent.request_record_id)
                                        .collect::<Vec<_>>();
                                    let gaps = diesel_async::RunQueryDsl::load::<
                                        CostAnalysisGapProjectionRowDb,
                                    >(
                                        cost_analysis_gap_projection::table
                                            .filter(
                                                cost_analysis_gap_projection::dsl::projection_epoch
                                                    .eq(active_epoch),
                                            )
                                            .filter(
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .eq_any(&ids),
                                            )
                                            .order((
                                                cost_analysis_gap_projection::dsl::request_record_id
                                                    .asc(),
                                                cost_analysis_gap_projection::dsl::ordinal.asc(),
                                            ))
                                            .select(CostAnalysisGapProjectionRowDb::as_select()),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(|source| {
                                        db_error("load cost analysis export gaps", source)
                                    })?
                                    .into_iter()
                                    .map(CostAnalysisGapProjectionRowDb::from_db)
                                    .collect::<Vec<_>>();
                                    let mut gaps_by_request = BTreeMap::<i64, Vec<_>>::new();
                                    for gap in gaps {
                                        gaps_by_request
                                            .entry(gap.request_record_id)
                                            .or_default()
                                            .push(gap);
                                    }
                                    rows.extend(projections.into_iter().map(|(parent, usage)| {
                                        let request_record_id = parent.request_record_id;
                                        StoredCostAnalysisProjection {
                                            parent,
                                            usage,
                                            gaps: gaps_by_request
                                                .remove(&request_record_id)
                                                .unwrap_or_default(),
                                        }
                                    }));
                                    if !gaps_by_request.is_empty() {
                                        return Err(integrity(
                                            "cost analysis export gap references a missing parent",
                                        ));
                                    }
                                    if batch_len < COST_ANALYSIS_QUERY_BATCH_MAX {
                                        break;
                                    }
                                }
                                if rows.len() != capacity {
                                    return Err(integrity(
                                        "cost analysis export snapshot count changed",
                                    ));
                                }
                                Ok(CostAnalysisExportSnapshot { rows })
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }
}
