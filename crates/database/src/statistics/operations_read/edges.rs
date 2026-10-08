//! Exact partial-minute source ranges. Identity predicates are bound before
//! loading any graph; all selected graphs are fetched in batches of at most 500.
use super::{
    PersistenceError, StatisticsOperationsQuery, StatisticsOperationsTotals, integrity,
    reader::Cells, scope::Scope,
};
use crate::statistics::{
    operations_projection::{OperationsProjectionCell, OperationsProjectionSource},
    read::ReadPlan,
};
use cyder_domain::{
    enums::RequestRecordStatus,
    statistics::{StatisticsRange, operations::*},
};
use diesel::{QueryableByName, sql_types::BigInt};

#[derive(Clone, Debug)]
struct Edge {
    period: i64,
    bucket: i64,
    start: i64,
    end: i64,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Edges {
    edges: Vec<Edge>,
}
#[derive(QueryableByName)]
pub(super) struct RequestId {
    #[diesel(sql_type=BigInt)]
    pub record_id: i64,
    #[diesel(sql_type=BigInt)]
    pub received_at: i64,
}
impl Edges {
    pub(super) fn fold_head_groups(
        &self,
        cells: &mut Cells,
        labels: &mut std::collections::BTreeMap<
            OperationsGroup,
            cyder_domain::statistics::self_statistics::SelfStatisticsLabel,
        >,
        source: &OperationsProjectionSource,
        selection: OperationsSelection,
    ) -> Result<(), PersistenceError> {
        let received = source.request.dimensions().received_at;
        let edges = self
            .edges
            .iter()
            .filter(|e| e.bucket == -1 && e.start <= received && received < e.end)
            .collect::<Vec<_>>();
        if edges.is_empty() {
            return Ok(());
        }
        for (group, cell) in source.contribution(selection)?.groups {
            for edge in &edges {
                cells
                    .entry((edge.period, -1, Some(group)))
                    .or_insert_with(|| StatisticsOperationsTotals::empty(selection.view))
                    .merge(&convert(&cell, source, selection))?;
            }
            if let Some(label) = cell.label {
                labels
                    .entry(group)
                    .and_modify(|old| old.merge_latest(&label))
                    .or_insert(label);
            }
        }
        Ok(())
    }

    pub(super) fn query(
        query: &StatisticsOperationsQuery,
        heads_only: bool,
    ) -> Result<Self, PersistenceError> {
        let mut result = Self::default();
        let mut interval =
            |period, bucket, range: StatisticsRange| -> Result<(), PersistenceError> {
                if range.start_ms < range.end_ms {
                    for (start, end) in ReadPlan::new(range.start_ms, range.end_ms)?.edges {
                        result.edges.push(Edge {
                            period,
                            bucket,
                            start,
                            end,
                        });
                    }
                }
                Ok(())
            };
        interval(0, -1, query.plan.current)?;
        if let Some(range) = query.plan.previous {
            interval(1, -1, range)?;
        }
        if !heads_only {
            for (index, b) in query.plan.current_buckets.iter().enumerate() {
                interval(
                    0,
                    index as i64,
                    StatisticsRange {
                        start_ms: b.start_ms,
                        end_ms: b.end_ms,
                    },
                )?;
            }
            for (index, b) in query.plan.previous_buckets.iter().enumerate() {
                interval(
                    1,
                    index as i64,
                    StatisticsRange {
                        start_ms: b.start_ms,
                        end_ms: b.end_ms,
                    },
                )?;
            }
        }
        Ok(result)
    }
    pub(super) fn sql(
        &self,
        selection: OperationsSelection,
        cursor: Option<(i64, i64)>,
    ) -> Result<Option<(String, Scope)>, PersistenceError> {
        if self.edges.is_empty() {
            return Ok(None);
        }
        let mut ranges = self
            .edges
            .iter()
            .map(|e| (e.start, e.end))
            .collect::<Vec<_>>();
        ranges.sort_unstable();
        let mut merged = Vec::<(i64, i64)>::new();
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut().filter(|last| last.1 >= start) {
                last.1 = last.1.max(end);
            } else {
                merged.push((start, end));
            }
        }
        let time = merged
            .iter()
            .map(|(start, end)| format!("(r.received_at>={start} AND r.received_at<{end})"))
            .collect::<Vec<_>>()
            .join(" OR ");
        let mut scope = super::source_scope::SourceScope::new(selection)?.scope;
        scope.predicate = format!("({time}) AND ({})", scope.predicate);
        if let Some((stamp, id)) = cursor {
            if stamp < 0 || id <= 0 {
                return Err(super::invalid("edge cursor"));
            }
            scope.predicate.push_str(&format!(
                " AND (r.received_at>{stamp} OR (r.received_at={stamp} AND r.record_id>{id}))"
            ));
        }
        let sql = format!(
            "SELECT r.record_id,r.received_at FROM request_record r LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN request_channel_api_snapshot cs ON cs.request_record_id=r.record_id LEFT JOIN request_diagnostic_context dc ON dc.request_record_id=r.record_id WHERE {} ORDER BY r.received_at,r.record_id LIMIT 500",
            scope.predicate
        );
        Ok(Some((sql, scope)))
    }
    pub(super) fn fold(
        &self,
        cells: &mut Cells,
        source: &OperationsProjectionSource,
        selection: OperationsSelection,
        groups: Option<&[OperationsGroup]>,
    ) -> Result<(), PersistenceError> {
        let received = source.request.dimensions().received_at;
        let projected = source.contribution(selection)?;
        if projected.total.request.counts.total().map_err(integrity)? == 0 {
            return Ok(());
        }
        for edge in self
            .edges
            .iter()
            .filter(|e| e.start <= received && received < e.end)
        {
            if let Some(groups) = groups {
                for group in groups {
                    if let Some(cell) = projected.groups.get(group) {
                        cells
                            .entry((edge.period, edge.bucket, Some(*group)))
                            .or_insert_with(|| StatisticsOperationsTotals::empty(selection.view))
                            .merge(&convert(cell, source, selection))?;
                    }
                }
            } else {
                cells
                    .entry((edge.period, edge.bucket, None))
                    .or_insert_with(|| StatisticsOperationsTotals::empty(selection.view))
                    .merge(&convert(&projected.total, source, selection))?;
            }
        }
        Ok(())
    }
}
fn convert(
    cell: &OperationsProjectionCell,
    source: &OperationsProjectionSource,
    selection: OperationsSelection,
) -> StatisticsOperationsTotals {
    let mut quality = cell.request.quality.clone();
    if selection.filters.status.is_none()
        && source.request.dimensions().status != RequestRecordStatus::Success
    {
        quality = cyder_domain::statistics::quality::OperationsQualityTotals {
            requests: quality.requests,
            ..Default::default()
        };
    }
    StatisticsOperationsTotals {
        totals: OperationsTotals {
            requests: cell.request.counts,
            component_count: cell.usage.component_count,
            tokens: cell.usage.tokens,
            usage: cell.usage.usage.clone(),
            valuation: cell.money.valuation.clone(),
            cost: cell.money.cost.clone(),
            wallet: cell.money.wallet.clone(),
        },
        quality,
        wallet_usd: cell.money.wallet_usd.clone(),
        invalid_timing_count: u64::from(
            selection.view == OperationsView::Request && source.invalid_timing,
        ),
        upstream_429_count: u64::from(cell.request.failure.is_some_and(|f| f.upstream_429_proven)),
        upstream_availability_failure_count: u64::from(
            cell.request
                .failure
                .is_some_and(|f| f.upstream_availability_failure),
        ),
    }
}
