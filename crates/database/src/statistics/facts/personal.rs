//! Whole-request User-owned facts. Currency, totals, trends and both model
//! pages belong to one read snapshot; lifetime is an explicit separate scope.
use super::{FactReadPlan, FactSnapshot, PersistenceError, integrity, ranking, scan};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        StatisticsBucketRange, StatisticsOperationsOrder, StatisticsOperationsPage,
        StatisticsOperationsQuery, StatisticsRepository, StatisticsSelfGroupRow,
        StatisticsSelfGroupsPage, StatisticsSelfPage, StatisticsSelfUsageQuery,
    },
};
use cyder_domain::{
    credit::AccountCurrency,
    enums::RequestRecordStatus,
    statistics::{
        StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
        self_statistics::*, v22::PersonalTotalsV22 as SelfStatisticsTotals,
    },
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use diesel_async::AsyncConnection;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactPersonalUsage {
    pub query_complete: bool,
    pub wallet_currency: AccountCurrency,
    pub totals: SelfStatisticsTotals,
    pub trend: Vec<SelfStatisticsTotals>,
    pub physical: StatisticsSelfGroupsPage,
    pub logical: StatisticsSelfGroupsPage,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactPersonalHome {
    pub query_complete: bool,
    pub lifetime: SelfStatisticsTotals,
    pub today: SelfStatisticsTotals,
    pub trend: Vec<SelfStatisticsTotals>,
}
#[derive(QueryableByName)]
struct Currency {
    #[diesel(sql_type=Text)]
    currency_code: String,
}
fn zero(currency: AccountCurrency) -> SelfStatisticsTotals {
    SelfStatisticsTotals {
        wallet: SelfStatisticsWalletTotals {
            currency: Some(currency),
            ..Default::default()
        },
        ..Default::default()
    }
}
fn selection(
    query: &StatisticsSelfUsageQuery,
    grouping: OperationsGrouping,
) -> OperationsSelection {
    let (primary_model_id, logical_model_id) = match query.filters.model {
        Some(SelfStatisticsModelFilter::Physical { id }) => (Some(id), None),
        Some(SelfStatisticsModelFilter::Logical { id }) => (None, Some(id)),
        None => (None, None),
    };
    OperationsSelection {
        view: OperationsView::Request,
        grouping,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters {
            user_id: Some(query.user_id),
            api_key_id: query.filters.api_key_id,
            primary_model_id,
            logical_model_id,
            operation: query.filters.operation,
            ..Default::default()
        },
    }
}
impl FactSnapshot {
    pub fn personal_totals(
        &self,
        currency: AccountCurrency,
    ) -> Result<SelfStatisticsTotals, PersistenceError> {
        let mut value = zero(currency);
        match self.request.dimensions().status {
            RequestRecordStatus::Success => value.requests.success_count = 1,
            RequestRecordStatus::Error => value.requests.error_count = 1,
            RequestRecordStatus::Cancelled => value.requests.cancelled_count = 1,
        }
        value.tokens = self.request.totals.tokens;
        value.usage = self.request.totals.usage;
        value.output_rates = cyder_domain::statistics::v22::RequestOutputRatesV22 {
            generation: self.quality.output_rate,
            end_to_end: self.quality.end_to_end_output_rate,
        };
        value
            .wallet
            .merge(SelfStatisticsWalletTotals::observe(self.personal_wallet))
            .map_err(integrity)?;
        Ok(value)
    }
}
struct Period {
    totals: SelfStatisticsTotals,
    lifetime: SelfStatisticsTotals,
    trend: Vec<SelfStatisticsTotals>,
    currency: AccountCurrency,
}
impl Period {
    fn fold(
        &mut self,
        source: FactSnapshot,
        query: &StatisticsSelfUsageQuery,
        lifetime: bool,
    ) -> Result<(), PersistenceError> {
        if source.request.dimensions().user.as_ref().map(|u| u.id) != Some(query.user_id) {
            return Err(integrity("personal owner mismatch"));
        }
        let value = source.personal_totals(self.currency)?;
        if lifetime {
            self.lifetime.merge(value).map_err(integrity)?;
        }
        let at = source.request.dimensions().received_at;
        if query.from_ms <= at && at < query.to_ms {
            self.totals.merge(value).map_err(integrity)?;
            let index = query.buckets.partition_point(|b| b.end_ms <= at);
            self.trend
                .get_mut(index)
                .ok_or_else(|| integrity("personal fact outside buckets"))?
                .merge(value)
                .map_err(integrity)?;
        }
        Ok(())
    }
}
struct Page {
    rows: BTreeMap<OperationsGroup, StatisticsSelfGroupRow>,
    labels: BTreeMap<OperationsGroup, SelfStatisticsLabel>,
    currency: AccountCurrency,
}
impl Page {
    fn fold(
        &mut self,
        source: FactSnapshot,
        selection: OperationsSelection,
    ) -> Result<(), PersistenceError> {
        let value = source.personal_totals(self.currency)?;
        for (group, cell) in source.contribution(selection)?.groups {
            let Some(row) = self.rows.get_mut(&group) else {
                continue;
            };
            row.totals.merge(value).map_err(integrity)?;
            if let Some(label) = cell.label {
                self.labels
                    .entry(group)
                    .and_modify(|v| v.merge_latest(&label))
                    .or_insert(label);
            }
        }
        Ok(())
    }
}
struct Snapshot {
    usage: FactPersonalUsage,
    lifetime: SelfStatisticsTotals,
}
impl StatisticsRepository {
    pub async fn personal_facts_usage(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
    ) -> Result<FactPersonalUsage, PersistenceError> {
        Ok(Self::personal_facts_inner(
            database,
            query,
            false,
            #[cfg(any(test, feature = "test-support"))]
            None,
        )
        .await?
        .usage)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn personal_facts_usage_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
        barrier: super::FactReadBarrier,
    ) -> Result<FactPersonalUsage, PersistenceError> {
        Ok(
            Self::personal_facts_inner(database, query, false, Some(barrier))
                .await?
                .usage,
        )
    }
    pub async fn personal_facts_home(
        database: &DatabaseRuntime,
        user_id: i64,
        from_ms: i64,
        to_ms: i64,
        buckets: Vec<StatisticsBucketRange>,
    ) -> Result<FactPersonalHome, PersistenceError> {
        let snapshot = Self::personal_facts_inner(
            database,
            StatisticsSelfUsageQuery {
                user_id,
                from_ms,
                to_ms,
                filters: SelfStatisticsFilters::default(),
                buckets,
                physical_page: StatisticsSelfPage {
                    limit: 1,
                    offset: 0,
                },
                logical_page: StatisticsSelfPage {
                    limit: 1,
                    offset: 0,
                },
            },
            true,
            #[cfg(any(test, feature = "test-support"))]
            None,
        )
        .await?;
        Ok(FactPersonalHome {
            query_complete: true,
            lifetime: snapshot.lifetime,
            today: snapshot.usage.totals,
            trend: snapshot.usage.trend,
        })
    }
    async fn personal_facts_inner(
        database: &DatabaseRuntime,
        query: StatisticsSelfUsageQuery,
        lifetime: bool,
        #[cfg(any(test, feature = "test-support"))] barrier: Option<super::FactReadBarrier>,
    ) -> Result<Snapshot, PersistenceError> {
        query.validate()?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move|connection|Box::pin(async move {
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models, {
                conn.transaction::<_,PersistenceError,_>(async move|conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await.map_err(PersistenceError::from)?;}
                    let currency=diesel_async::RunQueryDsl::get_result::<Currency>(diesel::sql_query("SELECT a.currency_code FROM credit_account a JOIN users u ON u.id=a.user_id WHERE a.user_id=$1").bind::<BigInt,_>(query.user_id),&mut *conn).await.map_err(PersistenceError::from)?.currency_code.parse::<AccountCurrency>().map_err(integrity)?;
                    #[cfg(any(test,feature="test-support"))]
                    if let Some(barrier)=barrier {barrier.pause().await;}
                    let selected=selection(&query,OperationsGrouping::Physical);
                    let range=StatisticsRange {start_ms:query.from_ms,end_ms:query.to_ms};
                    let plan=if lifetime {FactReadPlan::lifetime_until(selected,query.to_ms)?} else {FactReadPlan::ranges(selected,vec![range])?.with_usage()}.for_user(query.user_id)?;
                    let period=scan::fold_connection(conn,&budget,plan,Period {totals:zero(currency),lifetime:zero(currency),trend:vec![zero(currency);query.buckets.len()],currency},|p,source|p.fold(source,&query,lifetime)).await?;
                    let mut pages=Vec::with_capacity(2);
                    for (grouping,page) in [(OperationsGrouping::Physical,query.physical_page),(OperationsGrouping::Logical,query.logical_page)] {
                        let selected=selection(&query,grouping);
                        let mut items=Vec::new();let mut total=0;
                        if !lifetime && query.from_ms<query.to_ms {
                            let mut comparison=OperationsComparisonPlan::for_custom(range,StatisticsTimezone::parse("UTC").map_err(integrity)?,query.to_ms,selected).map_err(integrity)?;
                            comparison.previous=None;comparison.previous_buckets.clear();
                            let ranked_query=StatisticsOperationsQuery {plan:comparison,page:StatisticsOperationsPage {limit:page.limit,offset:page.offset},order:StatisticsOperationsOrder::Requests,include_usage_details:false};
                            crate::runtime::query_read::before_statement(conn).await?;
                            let ranked=diesel_async::RunQueryDsl::load::<ranking::RankRow>(scan::bind(ranking::query(&ranked_query,postgres)?),&mut *conn).await.map_err(PersistenceError::from)?;
                            total=ranked.first().map_or(0,|r|r.total);let mut groups=Vec::new();
                            for row in ranked {if row.exceeded!=0 {return Err(integrity("personal rank overflow"));}if let (Some(kind),Some(id))=(row.kind,row.id) {groups.push(ranking::group(&kind,id)?);}}
                            let mut accumulator=Page {rows:groups.iter().map(|g|(*g,StatisticsSelfGroupRow {group:*g,name:None,totals:zero(currency)})).collect(),labels:BTreeMap::new(),currency};
                            if !groups.is_empty() {let mut plan=FactReadPlan::ranges(selected,vec![range])?.with_usage().for_user(query.user_id)?;plan.groups=Some(groups.clone());accumulator=scan::fold_connection(conn,&budget,plan,accumulator,|p,source|p.fold(source,selected)).await?;}
                            for group in groups {let mut row=accumulator.rows.remove(&group).expect("bounded personal group");row.name=accumulator.labels.remove(&group).map(|l|l.name);items.push(row);}
                        }
                        pages.push(StatisticsSelfGroupsPage {items,total,page});
                    }
                    let logical=pages.pop().expect("logical page");let physical=pages.pop().expect("physical page");
                    Ok(Snapshot {usage:FactPersonalUsage {query_complete:true,wallet_currency:currency,totals:period.totals,trend:period.trend,physical,logical},lifetime:period.lifetime})
                }).await
            })
        })).await
    }
}
