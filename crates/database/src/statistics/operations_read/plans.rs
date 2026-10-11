//! Native plans for the same statement builders used by production reads.
use super::*;
use diesel::{
    QueryableByName,
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::NamedRow,
    sql_types::Text,
};

struct Explain {
    line: String,
}
impl<DB> QueryableByName<DB> for Explain
where
    DB: Backend,
    String: FromSql<Text, DB>,
{
    fn build<'a>(row: &impl NamedRow<'a, DB>) -> SqlResult<Self> {
        let line = NamedRow::get::<Text, String>(row, "detail")
            .or_else(|_| NamedRow::get::<Text, String>(row, "QUERY PLAN"))?;
        Ok(Self { line })
    }
}
#[derive(Clone, Debug)]
pub struct StatisticsOperationsNativePlan {
    pub statement: String,
    pub sql: String,
    pub parameters: Vec<serde_json::Value>,
    pub lines: Vec<String>,
}
fn queries(
    query: &StatisticsOperationsQuery,
    postgres: bool,
) -> Result<Vec<(String, String, scope::Scope)>, PersistenceError> {
    let mut result = Vec::new();
    let segments = segments::Segments::query(query);
    if !segments.is_empty() {
        let (template, scope) = segments.sql(query.plan.selection, false)?;
        let mut add = |name: &str, fields: String, joins: &str, extra: &str, group: &str| {
            result.push((
                name.to_owned(),
                reader::sql(
                    &template,
                    &format!("s.period,s.bucket,{fields}"),
                    joins,
                    extra,
                    group,
                ),
                scope.clone(),
            ));
        };
        add(
            "numeric",
            numeric::fields(query.plan.selection.filters.status.is_some()),
            "LEFT JOIN statistics_operations_request r USING(row_key) LEFT JOIN statistics_operations_usage u USING(row_key)",
            "",
            "s.period,s.bucket",
        );
        add(
            "money",
            format!("m.metric,m.currency_code,{}", money::fields()),
            "JOIN statistics_operations_money m USING(row_key)",
            "",
            "s.period,s.bucket,m.metric,m.currency_code",
        );
        add(
            "quantity",
            quantity::fields(),
            "JOIN statistics_operations_quantity v USING(row_key)",
            "",
            &format!(
                "s.period,s.bucket,{}",
                quantity::KEYS.map(|k| format!("v.{k}")).join(",")
            ),
        );
        if query.plan.selection.view
            == cyder_domain::statistics::operations::OperationsView::Request
        {
            let extra = if query.plan.selection.filters.status.is_some() {
                ""
            } else {
                "AND k.status='SUCCESS'"
            };
            add(
                "quality",
                format!("q.metric,{}", quality::fields()),
                "JOIN statistics_operations_quality q USING(row_key)",
                extra,
                "s.period,s.bucket,q.metric",
            );
            add(
                "histogram",
                format!(
                    "h.metric,h.bucket_id,{}",
                    decode::count_fields("h", &["sample_count"])
                ),
                "JOIN statistics_operations_histogram h USING(row_key)",
                extra,
                "s.period,s.bucket,h.metric,h.bucket_id",
            );
        }
    }
    if let Some((sql, scope)) = page::query(query)? {
        result.push(("page".into(), sql, scope));
    }
    if let Some((sql, scope)) =
        edges::Edges::query(query, false)?.sql(query.plan.selection, None)?
    {
        result.push(("edges".into(), sql, scope));
    }
    result.push((
        "state".into(),
        state::page_sql(postgres).into(),
        scope::Scope {
            predicate: String::new(),
            values: vec![],
        },
    ));
    result.push((
        "projection_status".into(),
        state::projection_sql(postgres).into(),
        scope::Scope {
            predicate: String::new(),
            values: vec![],
        },
    ));
    Ok(result)
}
impl crate::statistics::StatisticsRepository {
    pub async fn operations_native_plans(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<Vec<StatisticsOperationsNativePlan>, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute};
        use diesel_async::AsyncConnection;
        query.validate()?;
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        let queries = queries(&query, postgres)?;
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
                            let mut result = Vec::new();
                            for (statement, sql, scope) in queries {
                                let parameters = scope
                                    .values
                                    .iter()
                                    .map(|value| match value {
                                        scope::Bind::Number(value) => serde_json::json!(value),
                                        scope::Bind::Text(value) => serde_json::json!(value),
                                    })
                                    .collect();
                                let explain = if postgres {
                                    format!("EXPLAIN (ANALYZE,BUFFERS) {sql}")
                                } else {
                                    format!("EXPLAIN QUERY PLAN {sql}")
                                };
                                let rows = diesel_async::RunQueryDsl::load::<Explain>(
                                    reader::bind(explain, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                result.push(StatisticsOperationsNativePlan {
                                    statement,
                                    sql,
                                    parameters,
                                    lines: rows.into_iter().map(|r| r.line).collect(),
                                });
                            }
                            Ok(result)
                        })
                        .await
                    })
                })
            })
            .await
    }
}
