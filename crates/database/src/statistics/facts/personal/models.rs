//! One chosen model dimension, exact full-range rank, then selected-page rows.
use super::*;
use crate::statistics::StatisticsSelfModelsQuery;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactPersonalModels {
    pub query_complete: bool,
    pub wallet_currency: AccountCurrency,
    pub models: StatisticsSelfGroupsPage,
}

impl StatisticsRepository {
    pub async fn personal_facts_models(
        database: &DatabaseRuntime,
        query: StatisticsSelfModelsQuery,
    ) -> Result<FactPersonalModels, PersistenceError> {
        query.validate()?;
        let grouping = match query.grouping {
            SelfStatisticsGrouping::Physical => OperationsGrouping::Physical,
            SelfStatisticsGrouping::Logical => OperationsGrouping::Logical,
        };
        let selected = selection(query.scope.user_id, query.scope.filters, grouping);
        let plan = FactReadPlan::ranges(selected, vec![query.scope.range])?
            .for_user(query.scope.user_id)?;
        let ranked_query = super::super::personal_ranking::query(&query, selected)?;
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
                    // Pagination must not conceal a corrupt debit or historical
                    // identity outside this page. Validate without aggregating.
                    scan::fold_connection(conn, &budget, plan.clone(), (), |_, _| Ok(())).await?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let ranked = diesel_async::RunQueryDsl::load::<ranking::RankRow>(
                        scan::bind(ranked_query), &mut *conn,
                    ).await.map_err(PersistenceError::from)?;
                    let total = ranked.first().map_or(0, |row| row.total);
                    let mut groups = Vec::new();
                    for row in ranked {
                        if row.exceeded != 0 { return Err(integrity("personal rank overflow")); }
                        if let (Some(kind), Some(id)) = (row.kind, row.id) {
                            groups.push(ranking::group(&kind, id)?);
                        }
                    }
                    let page = Page {
                        selection: selected,
                        rows: groups.iter().map(|group| (*group, StatisticsSelfGroupRow {
                            group: *group, name: None, totals: zero(currency),
                        })).collect(),
                        groups: groups.clone(), total, page: query.page, labels: BTreeMap::new(),
                    };
                    let mut plan = plan;
                    plan.groups = Some(groups);
                    let page = scan::fold_connection(conn, &budget, plan, page, |page, source| {
                        page.fold(&source, source.personal_summary_totals(currency)?)
                    }).await?;
                    Ok(FactPersonalModels { query_complete: true, wallet_currency: currency, models: page.finish() })
                }).await
            })
        })).await
    }
}
