//! Current details and success-only quality share one scan. Previous reads
//! reuse the ordinary summary fold and never load billing or build buckets.
use super::*;
use crate::statistics::{StatisticsSelfCurrentQuery, StatisticsSelfRangeQuery};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactPersonalCurrent {
    pub query_complete: bool,
    pub range: StatisticsRange,
    pub wallet_currency: AccountCurrency,
    pub totals: SelfStatisticsTotals,
    pub quality: OperationsQualityTotals,
    pub trend: Vec<SelfStatisticsTotals>,
}

impl StatisticsRepository {
    pub async fn personal_facts_previous(
        database: &DatabaseRuntime,
        query: StatisticsSelfRangeQuery,
    ) -> Result<FactPersonalSummary, PersistenceError> {
        query.validate()?;
        let plan = FactReadPlan::ranges(
            selection(query.user_id, query.filters, OperationsGrouping::Physical),
            vec![query.range],
        )?
        .for_user(query.user_id)?;
        Self::personal_summary_inner(database, plan, query.range).await
    }

    pub async fn personal_facts_current(
        database: &DatabaseRuntime,
        query: StatisticsSelfCurrentQuery,
    ) -> Result<FactPersonalCurrent, PersistenceError> {
        Self::personal_current_inner(
            database,
            query,
            #[cfg(any(test, feature = "test-support"))]
            None,
        )
        .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn personal_facts_current_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsSelfCurrentQuery,
        barrier: super::super::FactReadBarrier,
    ) -> Result<FactPersonalCurrent, PersistenceError> {
        Self::personal_current_inner(database, query, Some(barrier)).await
    }

    async fn personal_current_inner(
        database: &DatabaseRuntime,
        query: StatisticsSelfCurrentQuery,
        #[cfg(any(test, feature = "test-support"))] barrier: Option<super::super::FactReadBarrier>,
    ) -> Result<FactPersonalCurrent, PersistenceError> {
        query.validate()?;
        let plan = FactReadPlan::ranges(
            selection(
                query.scope.user_id,
                query.scope.filters,
                OperationsGrouping::Physical,
            ),
            vec![query.scope.range],
        )?
        .with_usage()
        .for_user(query.scope.user_id)?;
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
                    let currency = diesel_async::RunQueryDsl::get_result::<Currency>(
                        diesel::sql_query("SELECT a.currency_code FROM credit_account a JOIN users u ON u.id=a.user_id WHERE a.user_id=$1")
                            .bind::<BigInt, _>(query.scope.user_id), &mut *conn,
                    ).await.map_err(PersistenceError::from)?.currency_code
                        .parse::<AccountCurrency>().map_err(integrity)?;
                    #[cfg(any(test, feature = "test-support"))]
                    if let Some(barrier) = barrier { barrier.pause().await; }
                    scan::fold_connection(conn, &budget, plan, FactPersonalCurrent {
                        query_complete: true,
                        range: query.scope.range,
                        wallet_currency: currency,
                        totals: zero(currency),
                        quality: OperationsQualityTotals::default(),
                        trend: vec![zero(currency); query.buckets.len()],
                    }, |period, source| {
                        if source.request.dimensions().user.as_ref().map(|u| u.id) != Some(query.scope.user_id) {
                            return Err(integrity("personal owner mismatch"));
                        }
                        let value = source.personal_totals(currency)?;
                        period.totals.merge(value).map_err(integrity)?;
                        if source.request.dimensions().status == RequestRecordStatus::Success {
                            period.quality.merge(&source.quality).map_err(integrity)?;
                        }
                        let at = source.request.dimensions().received_at;
                        let index = query.buckets.partition_point(|b| b.end_ms <= at);
                        period.trend.get_mut(index).ok_or_else(|| integrity("personal fact outside buckets"))?
                            .merge(value).map_err(integrity)?;
                        Ok(())
                    }).await
                }).await
            })
        })).await
    }
}
