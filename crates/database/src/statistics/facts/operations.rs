//! Current/prior/trend/page facts under one read transaction; no watermarks.
use super::{
    FactCell, FactContribution, FactReadPlan, FactSnapshot, FactTotals, PersistenceError,
    integrity, ranking, scan,
};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        StatisticsOperationsModelRow, StatisticsOperationsModelsPage, StatisticsOperationsQuery,
        StatisticsOperationsResources, StatisticsRepository,
    },
};
use cyder_domain::statistics::{
    StatisticsRange,
    comparison::{ComparisonCoverageAssessment, ComparisonCoverageReason},
    operations::*,
    self_statistics::SelfStatisticsLabel,
};
use diesel_async::AsyncConnection;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactLifetime {
    pub request_count: u64,
    pub success_count: u64,
    pub error_count: u64,
    pub cancelled_count: u64,
    pub input_sum: u128,
    pub known_token_lower_bound: u128,
    pub cache_read_input_sum: u128,
    pub output_sum: u128,
    pub cache_ratio_read_sum: u128,
    pub cache_ratio_input_sum: u128,
    pub cache_ratio_valid_count: u64,
}
impl FactLifetime {
    fn fold(&mut self, source: &FactSnapshot) -> Result<(), PersistenceError> {
        let mut next = self.clone();
        let r = source.request.totals.requests;
        let t = source.request.totals.tokens;
        let u = &source.request.totals.usage;
        for (target, value) in [
            (&mut next.request_count, r.total().map_err(integrity)?),
            (&mut next.success_count, r.success),
            (&mut next.error_count, r.error),
            (&mut next.cancelled_count, r.cancelled),
            (
                &mut next.cache_ratio_valid_count,
                t.cache_ratio.valid_components,
            ),
        ] {
            *target = target
                .checked_add(value)
                .ok_or_else(|| integrity("lifetime count overflow"))?;
        }
        for (target, value) in [
            (&mut next.input_sum, u.input_tokens.known_sum),
            (
                &mut next.known_token_lower_bound,
                u.known_token_lower_bound.known_sum,
            ),
            (
                &mut next.cache_read_input_sum,
                u.cache_read_input_tokens.known_sum,
            ),
            (&mut next.output_sum, t.output.known_sum),
            (&mut next.cache_ratio_read_sum, t.cache_ratio.read_tokens),
            (
                &mut next.cache_ratio_input_sum,
                t.cache_ratio.total_input_tokens,
            ),
        ] {
            *target = target
                .checked_add(value)
                .ok_or_else(|| integrity("lifetime token overflow"))?;
        }
        *self = next;
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactOperationsPeriod {
    pub range: StatisticsRange,
    /// Successful complete query over retained facts; not a retention claim.
    pub query_complete: bool,
    pub totals: FactTotals,
    pub trend: Vec<FactTotals>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactOperationsSnapshot {
    pub resources: StatisticsOperationsResources,
    pub lifetime: FactLifetime,
    pub plan: cyder_domain::statistics::comparison::OperationsComparisonPlan,
    pub comparison: ComparisonCoverageAssessment,
    pub current: FactOperationsPeriod,
    pub previous: Option<FactOperationsPeriod>,
    pub models: StatisticsOperationsModelsPage,
    pub usage_details_included: bool,
}
struct Periods {
    current: FactOperationsPeriod,
    previous: Option<FactOperationsPeriod>,
}
impl Periods {
    fn new(plan: &cyder_domain::statistics::comparison::OperationsComparisonPlan) -> Self {
        let make = |range, n| FactOperationsPeriod {
            range,
            query_complete: true,
            totals: FactTotals::empty(plan.selection.view),
            trend: (0..n)
                .map(|_| FactTotals::empty(plan.selection.view))
                .collect(),
        };
        Self {
            current: make(plan.current, plan.current_buckets.len()),
            previous: plan.previous.map(|r| make(r, plan.previous_buckets.len())),
        }
    }
    fn fold(
        &mut self,
        source: &FactSnapshot,
        cell: &FactCell,
        query: &StatisticsOperationsQuery,
    ) -> Result<(), PersistenceError> {
        let at = source.request.dimensions().received_at;
        let value = FactTotals::from_cell(cell, source, query.plan.selection);
        for (period, buckets) in std::iter::once((&mut self.current, &query.plan.current_buckets))
            .chain(
                self.previous
                    .as_mut()
                    .map(|p| (p, &query.plan.previous_buckets)),
            )
        {
            if period.range.start_ms <= at && at < period.range.end_ms {
                period.totals.merge(&value)?;
                let index = buckets.partition_point(|bucket| bucket.end_ms <= at);
                if buckets
                    .get(index)
                    .is_some_and(|bucket| bucket.start_ms <= at && at < bucket.end_ms)
                {
                    period.trend[index].merge(&value)?;
                }
            }
        }
        Ok(())
    }
}
struct Groups {
    rows: BTreeMap<OperationsGroup, StatisticsOperationsModelRow>,
    labels: BTreeMap<OperationsGroup, SelfStatisticsLabel>,
}
impl Groups {
    fn fold(
        &mut self,
        source: &FactSnapshot,
        contribution: FactContribution,
        query: &StatisticsOperationsQuery,
    ) -> Result<(), PersistenceError> {
        let at = source.request.dimensions().received_at;
        for (group, cell) in contribution.groups {
            let Some(row) = self.rows.get_mut(&group) else {
                continue;
            };
            let value = FactTotals::from_cell(&cell, source, query.plan.selection);
            if query.plan.current.start_ms <= at && at < query.plan.current.end_ms {
                row.current.merge(&value)?;
            }
            if let Some(range) = query.plan.previous
                && range.start_ms <= at
                && at < range.end_ms
            {
                row.previous
                    .as_mut()
                    .ok_or_else(|| integrity("previous group visibility"))?
                    .merge(&value)?;
            }
            if let Some(label) = cell.label {
                self.labels
                    .entry(group)
                    .and_modify(|l| l.merge_latest(&label))
                    .or_insert(label);
            }
        }
        Ok(())
    }
}
impl StatisticsRepository {
    pub async fn operations_facts_snapshot(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<FactOperationsSnapshot, PersistenceError> {
        Self::operations_facts_snapshot_inner(
            database,
            query,
            #[cfg(any(test, feature = "test-support"))]
            None,
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn operations_facts_snapshot_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
        barrier: super::FactReadBarrier,
    ) -> Result<FactOperationsSnapshot, PersistenceError> {
        Self::operations_facts_snapshot_inner(database, query, Some(barrier)).await
    }
    async fn operations_facts_snapshot_inner(
        database: &DatabaseRuntime,
        query: StatisticsOperationsQuery,
        #[cfg(any(test, feature = "test-support"))] barrier: Option<super::FactReadBarrier>,
    ) -> Result<FactOperationsSnapshot, PersistenceError> {
        query.validate()?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models, {
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await.map_err(PersistenceError::from)?;}
                    let ranges=std::iter::once(query.plan.current).chain(query.plan.previous).collect::<Vec<_>>();
                    let details=query.include_usage_details || (query.plan.selection.view==OperationsView::Component && query.order==crate::statistics::StatisticsOperationsOrder::OutputTokens);
                    let plan=FactReadPlan::ranges(query.plan.selection,ranges)?;
                    let first_plan=plan.clone();
                    #[cfg(any(test, feature="test-support"))]
                    let first_plan=if let Some(barrier)=barrier {first_plan.test_pages(super::FACT_REQUEST_PAGE_SIZE,Some(barrier))?} else {first_plan};
                    crate::runtime::query_read::before_statement(conn).await?;
                    let ranked=diesel_async::RunQueryDsl::load::<ranking::RankRow>(scan::bind(ranking::query(&query,postgres)?),&mut *conn).await.map_err(PersistenceError::from)?;
                    let total=ranked.first().map_or(0,|r|r.total);
                    let mut selected=Vec::new();
                    for row in ranked {
                        if row.exceeded!=0 {return Err(integrity("exact rank cardinality or negative value"));}
                        match (row.kind,row.id) {(Some(kind),Some(id))=>selected.push(ranking::group(&kind,id)?),(None,None)=>{},_=>return Err(integrity("partial rank identity"))}
                    }
                    let groups=Groups {rows:selected.iter().map(|group|(*group,StatisticsOperationsModelRow {
                        group:*group,name:None,current:FactTotals::empty(query.plan.selection.view),previous:query.plan.previous.map(|_|FactTotals::empty(query.plan.selection.view)),
                    })).collect(),labels:BTreeMap::new()};
                    let mut first_plan=first_plan;
                    first_plan.projection_groups=Some(selected.clone());
                    let (periods,mut groups)=scan::fold_connection(conn,&budget,first_plan,(Periods::new(&query.plan),groups),|state,source| {
                        let contribution=source.contribution(query.plan.selection)?;
                        state.0.fold(&source,&contribution.total,&query)?;
                        state.1.fold(&source,contribution,&query)
                    }).await?;
                    let items=selected.into_iter().map(|g| {
                        let mut row=groups.rows.remove(&g).expect("selected bounded row");row.name=groups.labels.remove(&g).map(|l|l.name);row
                    }).collect();
                    let lifetime_selection=OperationsSelection {view:OperationsView::Request,grouping:OperationsGrouping::Physical,filters:OperationsFilters::default(),money_metric:OperationsMoneyMetric::Valuation};
                    let lifetime=scan::fold_connection(conn,&budget,FactReadPlan::lifetime(lifetime_selection)?,FactLifetime::default(),|totals,source|totals.fold(&source)).await?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let resources=diesel_async::RunQueryDsl::get_result::<StatisticsOperationsResources>(diesel::sql_query("SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS providers,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS models,(SELECT COUNT(*) FROM logical_model WHERE deleted_at IS NULL) AS logical_models,(SELECT COUNT(*) FROM rate_card WHERE archived_at IS NULL) AS rate_cards,(SELECT COUNT(*) FROM user_group WHERE deleted_at IS NULL) AS user_groups,(SELECT COUNT(*) FROM users) AS users,(SELECT COUNT(*) FROM users WHERE is_enabled=TRUE) AS enabled_users"),&mut *conn).await.map_err(PersistenceError::from)?;
                    let comparison=ComparisonCoverageAssessment {comparable:query.plan.previous.is_some(),reasons:if query.plan.previous.is_some() {BTreeSet::new()} else {BTreeSet::from([ComparisonCoverageReason::PreviousUnavailable])},length_differs:query.plan.adjustments.length_differs};
                    Ok(FactOperationsSnapshot {resources,lifetime,plan:query.plan,comparison,
                        current:periods.current,previous:periods.previous,usage_details_included:details,models:StatisticsOperationsModelsPage {items,total,page:query.page}})
                }).await
            })
        })).await
    }
}
