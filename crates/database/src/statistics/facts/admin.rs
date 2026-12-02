//! Independent management blocks over the same immutable ordinary facts.
use super::{FactCell, FactReadPlan, PersistenceError, StatisticsFacts, integrity, invalid};
use crate::{
    runtime::DatabaseRuntime,
    statistics::{StatisticsOperationsPage, StatisticsRepository},
};
use cyder_domain::statistics::{
    StatisticsRange,
    admin_time::AdminStatisticsTimePlan,
    operations::*,
    quality::OperationsQualityTotals,
    request::{MoneyTotals, StatisticsGroup, StatisticsGrouping, UsageTotals},
};
use std::collections::BTreeMap;
mod models;

#[derive(Clone, Debug)]
pub struct StatisticsAdminScope {
    pub time: AdminStatisticsTimePlan,
    pub view: OperationsView,
    pub filters: OperationsFilters,
}
impl StatisticsAdminScope {
    pub(super) fn selection(&self, grouping: StatisticsGrouping) -> OperationsSelection {
        OperationsSelection {
            view: self.view,
            filters: self.filters,
            money_metric: OperationsMoneyMetric::Valuation,
            grouping: if grouping == StatisticsGrouping::Logical {
                OperationsGrouping::Logical
            } else {
                OperationsGrouping::Physical
            },
        }
    }
    pub fn validate(&self) -> Result<(), PersistenceError> {
        if self.time.as_of_ms < 0
            || self.time.as_of_ms % 1000 != 0
            || self.time.current.end_ms > self.time.as_of_ms
            || self
                .time
                .previous
                .is_some_and(|p| p.end_ms > self.time.current.start_ms)
        {
            return Err(invalid("management time plan"));
        }
        crate::statistics::types_operations::validate_buckets(
            self.time.current,
            &self.time.current_buckets,
        )?;
        FactReadPlan::ranges(
            self.selection(StatisticsGrouping::Physical),
            std::iter::once(self.time.current)
                .chain(self.time.previous)
                .collect(),
        )?
        .validate()
    }
    fn plan(&self, range: StatisticsRange) -> Result<FactReadPlan, PersistenceError> {
        self.validate()?;
        FactReadPlan::ranges(self.selection(StatisticsGrouping::Physical), vec![range])
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsAdminSummary {
    pub requests: OperationsRequestCounts,
    pub usage: UsageTotals,
    pub money: MoneyTotals,
}
impl StatisticsAdminSummary {
    pub fn observe(&mut self, cell: &FactCell) -> Result<(), PersistenceError> {
        let mut next = self.clone();
        next.requests
            .merge(cell.request.counts)
            .map_err(integrity)?;
        let (u, t) = (&cell.usage.usage, &cell.usage.tokens);
        next.usage
            .merge(UsageTotals {
                quantities: [
                    u.known_token_lower_bound,
                    u.input_tokens,
                    u.output_tokens,
                    t.uncached_input,
                    t.cache_read_input,
                    t.cache_write_input,
                    u.input_images,
                    u.output_images,
                ],
                cache_ratio: u.cache_ratio,
            })
            .map_err(integrity)?;
        next.money.merge(&cell.money.paired).map_err(integrity)?;
        *self = next;
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct StatisticsAdminCurrent {
    pub summary: StatisticsAdminSummary,
    pub quality: OperationsQualityTotals,
    pub trend: Vec<StatisticsAdminSummary>,
}
#[derive(Clone, Debug)]
pub struct StatisticsAdminModelsQuery {
    pub scope: StatisticsAdminScope,
    pub grouping: StatisticsGrouping,
    pub order: super::FactRankMetric,
    pub descending: bool,
    pub page: StatisticsOperationsPage,
}
#[derive(Clone, Debug)]
pub struct StatisticsAdminModelRow {
    pub group: StatisticsGroup,
    pub name: Option<String>,
    pub provider_name: Option<String>,
    pub enabled: Option<bool>,
    pub deleted: bool,
    pub current: StatisticsAdminSummary,
    pub previous: Option<StatisticsAdminSummary>,
}
#[derive(Clone, Debug)]
pub struct StatisticsAdminModels {
    pub total: i64,
    pub page: StatisticsOperationsPage,
    pub rows: Vec<StatisticsAdminModelRow>,
}
impl StatisticsRepository {
    pub async fn admin_current(
        database: &DatabaseRuntime,
        scope: StatisticsAdminScope,
    ) -> Result<StatisticsAdminCurrent, PersistenceError> {
        let selection = scope.selection(StatisticsGrouping::Physical);
        let plan = scope.plan(scope.time.current)?;
        let plan = if scope.view == OperationsView::Component {
            plan.summary_only()
        } else {
            plan
        };
        let initial = StatisticsAdminCurrent {
            summary: Default::default(),
            quality: Default::default(),
            trend: vec![Default::default(); scope.time.current_buckets.len()],
        };
        StatisticsFacts::fold(database, plan, initial, move |state, source| {
            let cell = source.contribution(selection)?.total;
            state.summary.observe(&cell)?;
            state
                .quality
                .merge(&cell.request.quality)
                .map_err(integrity)?;
            let at = source.request.dimensions().received_at;
            let slot = scope
                .time
                .current_buckets
                .partition_point(|bucket| bucket.end_ms <= at);
            let bucket = scope
                .time
                .current_buckets
                .get(slot)
                .filter(|bucket| bucket.start_ms <= at)
                .ok_or_else(|| integrity("current fact outside current display buckets"))?;
            let _ = bucket;
            state.trend[slot].observe(&cell)
        })
        .await
    }
    pub async fn admin_previous(
        database: &DatabaseRuntime,
        scope: StatisticsAdminScope,
    ) -> Result<StatisticsAdminSummary, PersistenceError> {
        let range = scope
            .time
            .previous
            .ok_or_else(|| invalid("this time selection has no previous period"))?;
        let selection = scope.selection(StatisticsGrouping::Physical);
        StatisticsFacts::fold(
            database,
            scope.plan(range)?.summary_only(),
            Default::default(),
            move |state: &mut StatisticsAdminSummary, source| {
                state.observe(&source.contribution(selection)?.total)
            },
        )
        .await
    }
    pub async fn admin_today(
        database: &DatabaseRuntime,
        scope: StatisticsAdminScope,
    ) -> Result<StatisticsAdminSummary, PersistenceError> {
        if scope.view != OperationsView::Request || scope.filters != OperationsFilters::default() {
            return Err(invalid("home requires REQUEST and all traffic"));
        }
        let selection = scope.selection(StatisticsGrouping::Physical);
        StatisticsFacts::fold(
            database,
            scope.plan(scope.time.current)?.summary_only(),
            Default::default(),
            move |state: &mut StatisticsAdminSummary, source| {
                state.observe(&source.contribution(selection)?.total)
            },
        )
        .await
    }
    pub async fn admin_lifetime(
        database: &DatabaseRuntime,
        as_of_ms: i64,
    ) -> Result<StatisticsAdminSummary, PersistenceError> {
        let selection = OperationsSelection {
            view: OperationsView::Request,
            grouping: OperationsGrouping::Physical,
            filters: Default::default(),
            money_metric: OperationsMoneyMetric::Valuation,
        };
        let plan = FactReadPlan::lifetime_until(selection, as_of_ms)?.summary_only();
        StatisticsFacts::fold(
            database,
            plan,
            Default::default(),
            move |state: &mut StatisticsAdminSummary, source| {
                state.observe(&source.contribution(selection)?.total)
            },
        )
        .await
    }
    pub async fn admin_analysis(
        database: &DatabaseRuntime,
        scope: StatisticsAdminScope,
    ) -> Result<OperationsQualityTotals, PersistenceError> {
        if scope.view != OperationsView::Request {
            return Err(invalid("analysis requires REQUEST"));
        }
        StatisticsFacts::fold(
            database,
            scope.plan(scope.time.current)?,
            OperationsQualityTotals::default(),
            move |state, source| state.merge(&source.quality).map_err(integrity),
        )
        .await
    }
}
