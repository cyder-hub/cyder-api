use super::{hook::ReadHook, *};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        STATISTICS_SCHEMA_EPOCH, StatisticsRepository, statistics_epoch, validate_statistics_epoch,
    },
};
use cyder_domain::statistics::{
    comparison::*, operations::OperationsView, self_statistics::SelfStatisticsLabel,
};
use diesel_async::AsyncConnection;
use std::collections::BTreeMap;

impl StatisticsRepository {
    /// Test-only cost observation of the exact first state read used by pages.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn operations_state_probe(
        database: &DatabaseRuntime,
    ) -> Result<(crate::statistics::StatisticsProjectionStatus, String), PersistenceError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let state = diesel_async::RunQueryDsl::load::<state::StateRow>(
                            state::Query::<true>,
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let state = state::State::decode(state)?;
                        validate_statistics_epoch(STATISTICS_SCHEMA_EPOCH, state.schema_epoch)?;
                        Ok((state.projection(), state.revision()))
                    })
                })
            })
            .await
    }

    pub async fn operations_snapshot(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<StatisticsOperationsSnapshot, PersistenceError> {
        Self::operations_snapshot_inner(database, query, ReadHook::default()).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn operations_snapshot_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
        barrier: super::hook::StatisticsOperationsReadBarrier,
    ) -> Result<StatisticsOperationsSnapshot, PersistenceError> {
        Self::operations_snapshot_inner(database, query, barrier.into()).await
    }
    async fn operations_snapshot_inner(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
        hook: ReadHook,
    ) -> Result<StatisticsOperationsSnapshot, PersistenceError> {
        query.validate()?;
        if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
            return Err(integrity("operations requires the current schema"));
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
                    async_db_execute!(connection as conn, no_models, {
                        conn.transaction::<_, PersistenceError, _>(async move |conn| {
                            if postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(
                                        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY",
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            // This read establishes the snapshot before the barrier and
                            // every aggregate, source edge, page, name and coverage read.
                            let state = diesel_async::RunQueryDsl::load::<state::StateRow>(
                                state::Query::<true>,
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let state = state::State::decode(state)?;
                            validate_statistics_epoch(STATISTICS_SCHEMA_EPOCH, state.schema_epoch)?;
                            hook.after_first_read().await;
                            let combined_quality=postgres && query.plan.selection.view==OperationsView::Request;
                            let mut cells =
                                reader::complete_buckets(&mut *conn, &query, None, false,!combined_quality).await?;
                            let edges = edges::Edges::query(&query, false)?;
                            let mut edge_groups = reader::Cells::new();
                            let mut names = BTreeMap::<_, SelfStatisticsLabel>::new();
                            let mut cursor = None;
                            while let Some((sql, scope)) =
                                edges.sql(query.plan.selection, cursor)?
                            {
                                let ids = diesel_async::RunQueryDsl::load::<edges::RequestId>(
                                    reader::bind(sql, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                if ids.is_empty() {
                                    break;
                                }
                                cursor = ids.last().map(|r| (r.received_at, r.record_id));
                                let sources = super::super::operations_projection::load_batch(
                                    &mut *conn,
                                    &ids.iter().map(|r| r.record_id).collect::<Vec<_>>(),
                                )
                                .await?;
                                for source in sources {
                                    edges.fold(&mut cells, &source, query.plan.selection, None)?;
                                    edges.fold_head_groups(
                                        &mut edge_groups,
                                        &mut names,
                                        &source,
                                        query.plan.selection,
                                    )?;
                                }
                                if ids.len() < 500 {
                                    break;
                                }
                            }
                            let mut total = 0;
                            let mut groups = Vec::new();
                            if let Some((sql, scope)) = page::with_edges(&query, &edge_groups)? {
                                let rows = diesel_async::RunQueryDsl::load::<page::PageRow>(
                                    reader::bind(sql, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                total = rows.first().map_or(0, |r| r.total);
                                for row in rows {
                                    match (row.group_kind, row.group_id) {
                                        (Some(kind), Some(id)) => {
                                            groups.push(grouping::decode(&kind, id)?)
                                        }
                                        (None, None) => {}
                                        _ => return Err(integrity("partial page identity")),
                                    }
                                }
                            }
                            let all_groups=usize::try_from(total).ok()==Some(groups.len());
                            let mut group_cells =
                                reader::complete_buckets(&mut *conn, &query, Some(&groups),all_groups,!combined_quality).await?;
                            for (coordinate, edge) in edge_groups {
                                if coordinate.2.is_some_and(|g| groups.contains(&g)) {
                                    group_cells
                                        .entry(coordinate)
                                        .or_insert_with(|| {
                                            StatisticsOperationsTotals::empty(
                                                query.plan.selection.view,
                                            )
                                        })
                                        .merge(&edge)?;
                                }
                            }
                            if combined_quality {
                                for (coordinate,quality) in reader::complete_request_quality(&mut *conn,&query,&groups).await? {
                                    let target=if coordinate.2.is_none() {&mut cells} else {&mut group_cells};
                                    target.entry(coordinate).or_insert_with(|| StatisticsOperationsTotals::empty(OperationsView::Request)).merge(&quality)?;
                                }
                            }
                            reader::merge_period_totals(&mut cells, query.plan.selection.view)?;
                            if let Some((sql, scope)) = page::labels(&query, &groups, all_groups)? {
                                let rows = diesel_async::RunQueryDsl::load::<page::LabelRow>(
                                    reader::bind(sql, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                for row in rows {
                                    if let Some(name) = row.name {
                                        let label = SelfStatisticsLabel {
                                            name,
                                            received_at: row.label_received_at,
                                            request_record_id: row.label_record_id,
                                        };
                                        names
                                            .entry(grouping::decode(&row.group_kind, row.group_id)?)
                                            .and_modify(|old| old.merge_latest(&label))
                                            .or_insert(label);
                                    }
                                }
                            }
                            let view = query.plan.selection.view;
                            let items = groups
                                .into_iter()
                                .map(|group| StatisticsOperationsModelRow {
                                    group,
                                    name: names.remove(&group).map(|l| l.name),
                                    current: group_cells
                                        .remove(&(0, -1, Some(group)))
                                        .unwrap_or_else(|| StatisticsOperationsTotals::empty(view)),
                                    previous: query.plan.previous.map(|_| {
                                        group_cells.remove(&(1, -1, Some(group))).unwrap_or_else(
                                            || StatisticsOperationsTotals::empty(view),
                                        )
                                    }),
                                })
                                .collect();
                            let current_coverage = state.coverage(query.plan.current);
                            let previous_coverage =
                                state.coverage(query.plan.previous.unwrap_or(query.plan.current));
                            let comparison = assess_comparison_coverage(
                                &query.plan,
                                current_coverage,
                                previous_coverage,
                            );
                            let mut period = |index, range, buckets: &[_], coverage| {
                                let trend = (0..buckets.len())
                                    .map(|b| {
                                        cells.remove(&(index, b as i64, None)).unwrap_or_else(
                                            || StatisticsOperationsTotals::empty(view),
                                        )
                                    })
                                    .collect();
                                StatisticsOperationsPeriod {
                                    range,
                                    projection: state.projection(),
                                    coverage_complete: period_complete(range, coverage),
                                    coverage,
                                    totals: cells
                                        .remove(&(index, -1, None))
                                        .unwrap_or_else(|| StatisticsOperationsTotals::empty(view)),
                                    trend,
                                }
                            };
                            let current = period(
                                0,
                                query.plan.current,
                                &query.plan.current_buckets,
                                current_coverage,
                            );
                            let previous = query.plan.previous.map(|range| {
                                period(1, range, &query.plan.previous_buckets, previous_coverage)
                            });
                            let resources = diesel_async::RunQueryDsl::get_result::<StatisticsOperationsResources>(
                                diesel::sql_query("SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS providers,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS models,(SELECT COUNT(*) FROM users) AS users,(SELECT COUNT(*) FROM users WHERE is_enabled=TRUE) AS enabled_users"),
                                &mut *conn,
                            ).await.map_err(PersistenceError::from)?;
                            let lifetime = diesel_async::RunQueryDsl::get_result::<crate::statistics::LifetimeRow>(
                                diesel::sql_query("SELECT request_count,success_count,error_count,cancelled_count,uncached_input_sum,cache_write_input_sum,cache_read_input_sum,output_sum,cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count FROM statistics_lifetime WHERE id=1"),
                                &mut *conn,
                            ).await.map_err(PersistenceError::from)?;
                            Ok(StatisticsOperationsSnapshot {
                                resources,
                                lifetime:lifetime.into(),
                                snapshot_revision: state.revision(),
                                plan: query.plan,
                                comparison,
                                current,
                                previous,
                                models: StatisticsOperationsModelsPage {
                                    items,
                                    total,
                                    page: query.page,
                                },
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
fn period_complete(
    range: cyder_domain::statistics::StatisticsRange,
    coverage: ComparisonCoverageInput,
) -> bool {
    coverage.state == ComparisonProjectionState::Ready
        && coverage
            .retained_from_ms
            .is_some_and(|t| t >= 0 && t <= range.start_ms)
        && coverage
            .projected_from_ms
            .is_some_and(|t| t >= 0 && t <= range.start_ms)
        && coverage
            .projected_through_ms
            .is_some_and(|t| t >= range.end_ms)
}
