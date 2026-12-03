//! Historical identities selected and paginated directly from frozen facts.
use super::{
    PersistenceError, integrity, scan,
    selection::{Bind, JOINS, Scope, SourceSelection},
};
use crate::{
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
    statistics::{
        StatisticsOperationsOption, StatisticsOperationsOptionKind,
        StatisticsOperationsOptionsQuery, StatisticsOperationsPage, StatisticsRepository,
    },
};
use cyder_domain::statistics::{StatisticsRange, operations::*};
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
pub(in crate::statistics) fn sql(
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
    let source = SourceSelection::new(selection)?;
    let mut scope = source.scope;
    let range = query.range;
    let observed = |id: &str, name: &str, joins: &str, extra: &str| {
        format!(
            "SELECT {id} AS id,{name} AS name,r.received_at,r.record_id FROM request_record r {JOINS} {joins} WHERE r.received_at>={} AND r.received_at<{} AND ({}) AND {id}>0 {extra}",
            range.start_ms, range.end_ms, scope.predicate
        )
    };
    let observed = match query.kind {
        StatisticsOperationsOptionKind::User => observed(
            "r.user_id",
            "u.nickname",
            "JOIN users u ON u.id=r.user_id JOIN api_key k ON k.id=r.api_key_id AND k.user_id=u.id",
            "",
        ),
        StatisticsOperationsOptionKind::Key => observed(
            "r.api_key_id",
            "kv.name",
            "JOIN api_key kv ON kv.id=r.api_key_id AND kv.user_id=r.user_id",
            "",
        ),
        StatisticsOperationsOptionKind::Logical => observed(
            "r.logical_model_id",
            "l.current_public_name",
            "JOIN logical_model l ON l.id=r.logical_model_id",
            "",
        ),
        StatisticsOperationsOptionKind::Primary => observed(
            "r.model_id",
            "m.current_public_name",
            "JOIN model m ON m.id=r.model_id",
            "",
        ),
        StatisticsOperationsOptionKind::Physical | StatisticsOperationsOptionKind::Provider => {
            let physical = query.kind == StatisticsOperationsOptionKind::Physical;
            let primary = observed(
                if physical {
                    "r.model_id"
                } else {
                    "r.provider_id"
                },
                if physical {
                    "m.current_public_name"
                } else {
                    "p.name"
                },
                "JOIN model m ON m.id=r.model_id JOIN provider p ON p.id=r.provider_id",
                &format!("AND ({})", source.primary),
            );
            if selection.view == OperationsView::Request {
                primary
            } else {
                let tool = observed(
                    if physical {
                        "tmv.model_id"
                    } else {
                        "COALESCE(tmv.provider_id,r.provider_id)"
                    },
                    if physical {
                        "m.current_public_name"
                    } else {
                        "p.name"
                    },
                    "JOIN request_record_tool t ON t.request_record_id=r.record_id LEFT JOIN model_version tmv ON tmv.id=t.model_version_id LEFT JOIN model m ON m.id=tmv.model_id JOIN provider p ON p.id=COALESCE(tmv.provider_id,r.provider_id)",
                    &format!("AND ({})", source.tool),
                );
                format!("{primary} UNION ALL {tool}")
            }
        }
    };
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactOperationsOptionsSnapshot {
    pub range: StatisticsRange,
    pub kind: StatisticsOperationsOptionKind,
    pub page: StatisticsOperationsPage,
    pub total: i64,
    pub items: Vec<StatisticsOperationsOption>,
}
impl StatisticsRepository {
    pub async fn operations_facts_options(
        database: &DatabaseRuntime,
        query: StatisticsOperationsOptionsQuery,
    ) -> Result<FactOperationsOptionsSnapshot, PersistenceError> {
        query.validate()?;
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
                            crate::runtime::query_read::before_statement(conn).await?;
                            let rows = diesel_async::RunQueryDsl::load::<OptionRow>(
                                scan::bind(scan::StatementPage {
                                    sql,
                                    scope,
                                    cacheable: false,
                                }),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let total = rows.first().map_or(0, |r| r.total);
                            let mut items = Vec::new();
                            for row in rows {
                                match (row.id, row.name) {
                                    (Some(id), name) => {
                                        OperationsFrozenIdentity {
                                            id,
                                            name: name.clone(),
                                        }
                                        .validate()
                                        .map_err(integrity)?;
                                        items.push(StatisticsOperationsOption { id, name });
                                    }
                                    (None, None) => {}
                                    _ => return Err(integrity("option name without identity")),
                                }
                            }
                            Ok(FactOperationsOptionsSnapshot {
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
