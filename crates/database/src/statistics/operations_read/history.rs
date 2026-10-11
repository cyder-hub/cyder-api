//! Narrow retained identities only. Names come from request snapshots and the
//! exact immutable version IDs recorded by that request/component.
use super::{
    hook::ReadHook,
    scope::{Bind, Scope},
    source_scope::{JOINS, SourceScope},
    *,
};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        STATISTICS_SCHEMA_EPOCH, StatisticsRepository, statistics_epoch, validate_statistics_epoch,
    },
};
use cyder_domain::statistics::operations::*;
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::AsyncConnection;

#[derive(QueryableByName)]
struct OptionRow {
    #[diesel(sql_type=Nullable<BigInt>)]
    id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type=BigInt)]
    total: i64,
}
pub(super) fn sql(
    query: &StatisticsOperationsOptionsQuery,
) -> Result<(String, Scope), PersistenceError> {
    let mut selection = query.selection;
    match query.kind {
        StatisticsOperationsOptionKind::User => selection.filters.user_id = None,
        StatisticsOperationsOptionKind::Key => selection.filters.api_key_id = None,
        StatisticsOperationsOptionKind::Physical => selection.filters.physical_model_id = None,
        StatisticsOperationsOptionKind::Primary => selection.filters.primary_model_id = None,
        StatisticsOperationsOptionKind::Logical => selection.filters.logical_model_id = None,
        StatisticsOperationsOptionKind::Provider => selection.filters.provider_id = None,
    }
    let SourceScope {
        mut scope,
        component,
    } = SourceScope::new(selection)?;
    let (id,name,joins,extra)=match query.kind {
        StatisticsOperationsOptionKind::User=>("r.user_id","r.username_snapshot","", " AND EXISTS (SELECT 1 FROM api_key a WHERE a.id=r.api_key_id AND a.user_id=r.user_id) AND EXISTS (SELECT 1 FROM users u WHERE u.id=r.user_id)".to_owned()),
        StatisticsOperationsOptionKind::Key=>("r.api_key_id","kv.name","LEFT JOIN api_key_version kv ON kv.id=r.api_key_version_id AND kv.api_key_id=r.api_key_id",String::new()),
        StatisticsOperationsOptionKind::Logical=>("r.logical_model_id","COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name)","LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id",String::new()),
        StatisticsOperationsOptionKind::Primary=>("p.model_id","p.public_name","JOIN request_execution_component p ON p.request_record_id=r.record_id AND p.component_role='PRIMARY'",String::new()),
        StatisticsOperationsOptionKind::Physical=>("e.model_id","e.public_name","JOIN request_execution_component e ON e.request_record_id=r.record_id",format!(" AND ({component})")),
        StatisticsOperationsOptionKind::Provider=>("e.provider_id","pv.name","JOIN request_execution_component e ON e.request_record_id=r.record_id LEFT JOIN provider_version pv ON pv.id=e.provider_version_id AND pv.provider_id=e.provider_id",format!(" AND ({component})")),
    };
    let range = query.range;
    let observed = format!(
        "SELECT {id} AS id,{name} AS name,r.received_at,r.record_id FROM request_record r {JOINS} {joins} WHERE r.received_at>={} AND r.received_at<{} AND ({}){extra} AND {id}>0",
        range.start_ms, range.end_ms, scope.predicate
    );
    let search = if query.search.is_empty() {
        String::new()
    } else {
        let pattern = format!(
            "%{}%",
            query
                .search
                .replace('!', "!!")
                .replace('%', "!%")
                .replace('_', "!_")
        );
        scope.values.push(Bind::Text(pattern));
        let slot = format!("${}", scope.values.len());
        format!(
            " AND (LOWER(name) LIKE LOWER({slot}) ESCAPE '!' OR CAST(id AS TEXT) LIKE {slot} ESCAPE '!')"
        )
    };
    let sql = format!(
        "WITH observed AS ({observed}),ranked AS (SELECT id,name,ROW_NUMBER() OVER (PARTITION BY id ORDER BY CASE WHEN name IS NULL THEN 1 ELSE 0 END,received_at DESC,record_id DESC) AS ordinal FROM observed),named AS (SELECT id,name FROM ranked WHERE ordinal=1{search}),selected AS (SELECT id,name FROM named ORDER BY id LIMIT {} OFFSET {}) SELECT selected.id,selected.name,CAST((SELECT COUNT(*) FROM named) AS BIGINT) AS total FROM (SELECT 1 AS singleton) one LEFT JOIN selected ON 1=1 ORDER BY selected.id",
        query.page.limit, query.page.offset
    );
    Ok((sql, scope))
}
impl StatisticsRepository {
    pub async fn operations_history_options(
        database: &DatabaseRuntime,
        query: StatisticsOperationsOptionsQuery,
    ) -> Result<StatisticsOperationsOptionsSnapshot, PersistenceError> {
        Self::operations_history_options_inner(database, query, ReadHook::default()).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn operations_history_options_with_test_barrier(
        database: &DatabaseRuntime,
        query: StatisticsOperationsOptionsQuery,
        barrier: super::hook::StatisticsOperationsReadBarrier,
    ) -> Result<StatisticsOperationsOptionsSnapshot, PersistenceError> {
        Self::operations_history_options_inner(database, query, barrier.into()).await
    }
    async fn operations_history_options_inner(
        database: &DatabaseRuntime,
        query: StatisticsOperationsOptionsQuery,
        hook: ReadHook,
    ) -> Result<StatisticsOperationsOptionsSnapshot, PersistenceError> {
        query.validate()?;
        if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
            return Err(integrity("operations history requires the current schema"));
        }
        let (sql, scope) = sql(&query)?;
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
                            let state = diesel_async::RunQueryDsl::load::<state::StateRow>(
                                state::Query::<true>,
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let state = state::State::decode(state)?;
                            validate_statistics_epoch(STATISTICS_SCHEMA_EPOCH, state.schema_epoch)?;
                            hook.after_first_read().await;
                            let rows = diesel_async::RunQueryDsl::load::<OptionRow>(
                                reader::bind(sql, &scope),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let total = rows.first().map_or(0, |r| r.total);
                            let mut items = Vec::new();
                            for row in rows {
                                if let Some(id) = row.id {
                                    if id <= 0 {
                                        return Err(integrity(
                                            "nonpositive historical option identity",
                                        ));
                                    }
                                    OperationsFrozenIdentity {
                                        id,
                                        name: row.name.clone(),
                                    }
                                    .validate()
                                    .map_err(integrity)?;
                                    items.push(StatisticsOperationsOption { id, name: row.name });
                                } else if row.name.is_some() {
                                    return Err(integrity("historical name without identity"));
                                }
                            }
                            Ok(StatisticsOperationsOptionsSnapshot {
                                snapshot_revision: state.revision(),
                                projection: state.projection(),
                                range: query.range,
                                kind: query.kind,
                                page: query.page,
                                total,
                                items,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}
