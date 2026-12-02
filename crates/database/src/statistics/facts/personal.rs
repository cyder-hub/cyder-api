//! Session-owned summaries, current details and one chosen model page.
use super::{FactReadPlan, FactSnapshot, PersistenceError, integrity, ranking, scan};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        StatisticsRepository, StatisticsSelfGroupRow, StatisticsSelfGroupsPage, StatisticsSelfPage,
    },
};
use cyder_domain::{
    credit::AccountCurrency,
    enums::RequestRecordStatus,
    statistics::{
        StatisticsRange, operations::*, quality::OperationsQualityTotals, self_statistics::*,
        totals::PersonalTotals as SelfStatisticsTotals, totals::RequestUsageTotals,
    },
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use diesel_async::AsyncConnection;
use std::collections::BTreeMap;

mod current;
pub use current::FactPersonalCurrent;
mod models;
pub use models::FactPersonalModels;

/// Ordinary-column summary only: no trend, quality, comparison or model pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactPersonalSummary {
    pub query_complete: bool,
    pub range: StatisticsRange,
    pub requests: OperationsRequestCounts,
    pub usage: RequestUsageTotals,
    pub token_partial_requests: u64,
    pub wallet: SelfStatisticsWalletTotals,
}

impl FactPersonalSummary {
    fn fold(&mut self, source: &FactSnapshot) -> Result<(), PersistenceError> {
        self.requests
            .merge(source.request.totals.requests)
            .map_err(integrity)?;
        self.usage
            .merge(&source.request.totals.usage)
            .map_err(integrity)?;
        self.token_partial_requests = self
            .token_partial_requests
            .checked_add(u64::from(
                source.usage_completeness
                    == Some(cyder_domain::usage::observation::UsageFactCompleteness::Partial),
            ))
            .ok_or_else(|| integrity("personal usage coverage overflow"))?;
        self.wallet
            .merge(SelfStatisticsWalletTotals::observe(source.personal_wallet))
            .map_err(integrity)
    }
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
    user_id: i64,
    filters: SelfStatisticsFilters,
    grouping: OperationsGrouping,
) -> OperationsSelection {
    let (primary_model_id, logical_model_id) = match filters.model {
        Some(SelfStatisticsModelFilter::Physical { id }) => (Some(id), None),
        Some(SelfStatisticsModelFilter::Logical { id }) => (None, Some(id)),
        None => (None, None),
    };
    OperationsSelection {
        view: OperationsView::Request,
        grouping,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters {
            user_id: Some(user_id),
            api_key_id: filters.api_key_id,
            primary_model_id,
            logical_model_id,
            operation: filters.operation,
            ..Default::default()
        },
    }
}
impl FactSnapshot {
    pub fn personal_totals(
        &self,
        currency: AccountCurrency,
    ) -> Result<SelfStatisticsTotals, PersistenceError> {
        let mut value = self.personal_summary_totals(currency)?;
        value.output_rates = cyder_domain::statistics::totals::RequestOutputRates {
            generation: self.quality.output_rate,
            end_to_end: self.quality.end_to_end_output_rate,
        };
        Ok(value)
    }

    fn personal_summary_totals(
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
        value.token_partial_requests = u64::from(
            self.usage_completeness
                == Some(cyder_domain::usage::observation::UsageFactCompleteness::Partial),
        );
        value
            .wallet
            .merge(SelfStatisticsWalletTotals::observe(self.personal_wallet))
            .map_err(integrity)?;
        Ok(value)
    }
}
struct Page {
    selection: OperationsSelection,
    groups: Vec<OperationsGroup>,
    total: i64,
    page: StatisticsSelfPage,
    rows: BTreeMap<OperationsGroup, StatisticsSelfGroupRow>,
    labels: BTreeMap<OperationsGroup, SelfStatisticsLabel>,
}
impl Page {
    fn fold(
        &mut self,
        source: &FactSnapshot,
        value: SelfStatisticsTotals,
    ) -> Result<(), PersistenceError> {
        if self.rows.is_empty() {
            return Ok(());
        }
        for (group, cell) in source.contribution(self.selection)?.groups {
            let Some(row) = self.rows.get_mut(&group) else {
                continue;
            };
            row.totals.merge(value).map_err(integrity)?;
            if let Some(mut label) = cell.label {
                if matches!(group, OperationsGroup::Physical(_))
                    && let Some(provider) = source
                        .request
                        .primary
                        .as_ref()
                        .and_then(|owner| owner.provider.name.as_ref())
                {
                    label.name = format!("{provider}/{}", label.name);
                }
                self.labels
                    .entry(group)
                    .and_modify(|v| v.merge_latest(&label))
                    .or_insert(label);
            }
        }
        Ok(())
    }

    fn finish(mut self) -> StatisticsSelfGroupsPage {
        let items = self
            .groups
            .into_iter()
            .map(|group| {
                let mut row = self.rows.remove(&group).expect("bounded personal group");
                row.name = self.labels.remove(&group).map(|label| label.name);
                row
            })
            .collect();
        StatisticsSelfGroupsPage {
            items,
            total: self.total,
            page: self.page,
        }
    }
}
impl StatisticsRepository {
    pub async fn personal_facts_today(
        database: &DatabaseRuntime,
        user_id: i64,
        range: StatisticsRange,
    ) -> Result<FactPersonalSummary, PersistenceError> {
        if range.start_ms < 0
            || range.end_ms < range.start_ms
            || range.end_ms - range.start_ms > 32 * 86_400_000
        {
            return Err(super::invalid("personal summary range"));
        }
        let plan =
            FactReadPlan::ranges(summary_selection(user_id), vec![range])?.for_user(user_id)?;
        Self::personal_summary_inner(database, plan, range).await
    }

    pub async fn personal_facts_lifetime(
        database: &DatabaseRuntime,
        user_id: i64,
        as_of_ms: i64,
    ) -> Result<FactPersonalSummary, PersistenceError> {
        let plan = FactReadPlan::lifetime_until(summary_selection(user_id), as_of_ms)?
            .for_user(user_id)?;
        Self::personal_summary_inner(
            database,
            plan,
            StatisticsRange {
                start_ms: 0,
                end_ms: as_of_ms,
            },
        )
        .await
    }

    async fn personal_summary_inner(
        database: &DatabaseRuntime,
        plan: FactReadPlan,
        range: StatisticsRange,
    ) -> Result<FactPersonalSummary, PersistenceError> {
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                conn.transaction::<_, PersistenceError, _>(async move |conn| {
                    if postgres {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(
                            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"
                        ), &mut *conn).await.map_err(PersistenceError::from)?;
                    }
                    crate::runtime::query_read::before_statement(conn).await?;
                    let user_id = plan.selection.filters.user_id.expect("personal owner");
                    let currency = diesel_async::RunQueryDsl::get_result::<Currency>(
                        diesel::sql_query("SELECT a.currency_code FROM credit_account a JOIN users u ON u.id=a.user_id WHERE a.user_id=$1")
                            .bind::<BigInt, _>(user_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?.currency_code
                        .parse::<AccountCurrency>().map_err(integrity)?;
                    scan::fold_connection(conn, &budget, plan, FactPersonalSummary {
                        query_complete: true,
                        range,
                        requests: OperationsRequestCounts::default(),
                        usage: RequestUsageTotals::default(),
                        token_partial_requests: 0,
                        wallet: SelfStatisticsWalletTotals { currency: Some(currency), ..Default::default() },
                    }, |totals, source| totals.fold(&source)).await
                }).await
            })
        })).await
    }
}

fn summary_selection(user_id: i64) -> OperationsSelection {
    selection(
        user_id,
        SelfStatisticsFilters::default(),
        OperationsGrouping::Physical,
    )
}
