use super::*;
use crate::{
    runtime::{
        DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
        query_read::QueryReadScope,
    },
    statistics::{
        StatisticsOperationsResources,
        facts::{ranking, scan},
    },
};
use diesel::sql_types::{BigInt, Text};
use diesel_async::AsyncConnection;
mod names;

fn legacy_group(group: StatisticsGroupV24) -> Result<OperationsGroup, PersistenceError> {
    Ok(match group {
        StatisticsGroupV24::Physical(id) => OperationsGroup::Physical(id),
        StatisticsGroupV24::Logical(id) => OperationsGroup::Logical(id),
        StatisticsGroupV24::PhysicalDirect => OperationsGroup::PhysicalDirect,
        StatisticsGroupV24::Unknown => OperationsGroup::Unknown,
        StatisticsGroupV24::Provider(_) => {
            return Err(invalid(
                "provider grouping uses the whole inherited provider contribution",
            ));
        }
    })
}
fn native_group(group: OperationsGroup) -> StatisticsGroupV24 {
    match group {
        OperationsGroup::Physical(id) => StatisticsGroupV24::Physical(id),
        OperationsGroup::Logical(id) => StatisticsGroupV24::Logical(id),
        OperationsGroup::PhysicalDirect => StatisticsGroupV24::PhysicalDirect,
        OperationsGroup::Unknown => StatisticsGroupV24::Unknown,
    }
}
impl StatisticsRepository {
    pub async fn admin_models_v24(
        database: &DatabaseRuntime,
        query: StatisticsAdminModelsQueryV24,
    ) -> Result<StatisticsAdminModelsV24, PersistenceError> {
        query.scope.validate()?;
        query.page.validate()?;
        if ![20, 50, 100].contains(&query.page.limit) {
            return Err(invalid("models page limit must be 20,50 or 100"));
        }
        let selection = query.scope.selection(query.grouping);
        let rank = ranking::query_native(&ranking::FactRankQueryV24 {
            selection,
            current: query.scope.time.current,
            previous: query.scope.time.previous,
            page: query.page,
            grouping: query.grouping,
            metric: query.order,
            descending: query.descending,
        })?;
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    QueryReadScope::check_current(&budget)?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let ranked=diesel_async::RunQueryDsl::load::<ranking::RankRow>(scan::bind(rank),&mut *conn).await?;
                    let total=ranked.first().map_or(0,|row|row.total);
                    let mut groups=Vec::new();
                    for row in ranked {
                        if row.exceeded!=0 {return Err(integrity("management exact rank overflow"));}
                        match (row.kind,row.id) {
                            (Some(kind),Some(id))=>groups.push(ranking::group_v24(&kind,id)?),
                            (None,None)=>(),
                            _=>return Err(integrity("partial management rank identity")),
                        }
                    }
                    let names=names::load(conn,&budget,&groups).await?;
                    let mut rows=groups.iter().map(|group|(*group,StatisticsAdminModelRowV24 {
                        group:*group,name:None,provider_name:None,enabled:None,deleted:false,
                        current:Default::default(),previous:query.scope.time.previous.map(|_|Default::default()),
                    })).collect::<BTreeMap<_,_>>();
                    for (group,name) in names {if let Some(row)=rows.get_mut(&group) {
                        row.name=name.name; row.provider_name=name.provider_name; row.enabled=name.enabled; row.deleted=name.deleted;
                    }}
                    let mut plan=FactReadPlan::ranges(selection,std::iter::once(query.scope.time.current).chain(query.scope.time.previous).collect())?.summary_only();
                    if query.grouping!=StatisticsGroupingV24::Provider {
                        plan.projection_groups=Some(groups.iter().copied().map(legacy_group).collect::<Result<Vec<_>,_>>()?);
                    }
                    // Validate the entire selected fact range, including debits outside
                    // this model page, while retaining only the ranked page of groups.
                    let mut rows=scan::fold_connection(conn,&budget,plan,rows,move |rows,source| {
                        let at=source.request.dimensions().received_at;
                        let current=at>=query.scope.time.current.start_ms && at<query.scope.time.current.end_ms;
                        let contribution=source.contribution(selection)?;
                        let mut observe=|group,cell:&FactCell| {
                            let Some(row)=rows.get_mut(&group) else {return Ok(());};
                            if current {row.current.observe(cell)} else {
                                row.previous.as_mut().ok_or_else(||integrity("previous model fact without previous period"))?.observe(cell)
                            }
                        };
                        if query.grouping==StatisticsGroupingV24::Provider {
                            let group=source.request.provider.as_ref().map(|p|StatisticsGroupV24::Provider(p.id)).unwrap_or(StatisticsGroupV24::Unknown);
                            observe(group,&contribution.total)?;
                        } else {
                            for (group,cell) in contribution.groups {observe(native_group(group),&cell)?;}
                        }
                        Ok(())
                    }).await?;
                    Ok(StatisticsAdminModelsV24 {total,page:query.page,rows:groups.into_iter().map(|group|rows.remove(&group).expect("bounded selected group")).collect()})
                }).await
            })
        })).await
    }
    pub async fn admin_overview_v24(
        database: &DatabaseRuntime,
    ) -> Result<StatisticsOperationsResources, PersistenceError> {
        let budget = database.clone();
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            let postgres=matches!(&*connection,RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn,no_models,{
                conn.transaction::<_,PersistenceError,_>(async move |conn| {
                    if postgres {diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    QueryReadScope::check_current(&budget)?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    diesel_async::RunQueryDsl::get_result(diesel::sql_query("SELECT (SELECT COUNT(*) FROM provider WHERE deleted_at IS NULL) AS providers,(SELECT COUNT(*) FROM model WHERE deleted_at IS NULL) AS models,(SELECT COUNT(*) FROM logical_model WHERE deleted_at IS NULL) AS logical_models,(SELECT COUNT(*) FROM rate_card WHERE archived_at IS NULL) AS rate_cards,(SELECT COUNT(*) FROM user_group WHERE deleted_at IS NULL) AS user_groups,(SELECT COUNT(*) FROM users) AS users,(SELECT COUNT(*) FROM users WHERE is_enabled=TRUE) AS enabled_users"),&mut *conn).await.map_err(PersistenceError::from)
                }).await
            })
        })).await
    }
}
