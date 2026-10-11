//! Frozen global operations aggregates, database model pages and bounded exact
//! edge readers. Transaction ownership belongs to the snapshot entry point.

mod decode;
mod edges;
mod failure_sql;
mod grouping;
mod history;
mod hook;
mod money;
mod numeric;
mod page;
#[cfg(any(test, feature = "test-support"))]
mod plans;
mod quality;
mod quantity;
mod reader;
mod record;
mod scope;
mod segments;
mod snapshot;
mod source_scope;
pub(in crate::statistics) mod state;
mod types;

#[cfg(any(test, feature = "test-support"))]
pub use hook::StatisticsOperationsReadBarrier;
pub use numeric::StatisticsOperationsNumericTotals;
#[cfg(any(test, feature = "test-support"))]
pub use plans::StatisticsOperationsNativePlan;
pub use record::StatisticsOperationsRecordSelection;
pub(crate) use record::{OperationsRecordScope, numbered_parameters};
pub(crate) use scope::Bind as OperationsRecordBind;
pub use types::*;

use crate::error::PersistenceError;

fn invalid(message: &str) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(format!("invalid operations query: {message}")))
}

fn integrity(message: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("operations read integrity: {message}")))
}

#[cfg(any(test, feature = "test-support"))]
impl super::StatisticsRepository {
    pub async fn operations_failure_categories_probe(
        database: &crate::runtime::DatabaseRuntime,
        cases: Vec<cyder_domain::statistics::quality::QualityFailureEvidence>,
    ) -> Result<Vec<Option<String>>, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        use diesel::{
            QueryableByName,
            sql_types::{Nullable, Text},
        };
        #[derive(QueryableByName)]
        struct Category {
            #[diesel(sql_type=Nullable<Text>)]
            value: Option<String>,
        }
        if cases.is_empty() {
            return Ok(vec![]);
        }
        let rows = cases
            .iter()
            .enumerate()
            .map(|(index, c)| {
                let code = c
                    .code
                    .map(|c| format!("'{}'", c.as_str()))
                    .unwrap_or_else(|| "NULL".into());
                let api = if c.dispatched == Some(true) {
                    "'chat_completions'"
                } else {
                    "NULL"
                };
                let outcome = c
                    .upstream_outcome
                    .map(|v| format!("'{}'", serde_json::to_value(v).unwrap().as_str().unwrap()))
                    .unwrap_or_else(|| "NULL".into());
                let http = c
                    .upstream_http_status
                    .filter(|v| (100..=599).contains(v))
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "NULL".into());
                format!(
                    "(CAST({index} AS BIGINT),'{}',{code},{api},{outcome},CAST({http} AS BIGINT))",
                    c.status.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "WITH cases(id,status,error_code,api_id,upstream_outcome,upstream_http_status) AS (VALUES {rows}) SELECT {} AS value FROM cases r JOIN cases cs ON cs.id=r.id JOIN cases rd ON rd.id=r.id ORDER BY r.id",
            failure_sql::expression()
        );
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::load::<Category>(
                            diesel::sql_query(sql),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| rows.into_iter().map(|r| r.value).collect())
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn operations_exact_totals_probe(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<Vec<((i64, i64), StatisticsOperationsTotals)>, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        use diesel_async::AsyncConnection;
        query.validate()?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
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
                            let mut cells =
                                reader::complete_buckets(&mut *conn, &query, None, false, true)
                                    .await?;
                            let edges = edges::Edges::query(&query, false)?;
                            let mut cursor = None;
                            while let Some((sql, scope)) =
                                edges.sql(query.plan.selection, cursor)?
                            {
                                let ids = diesel_async::RunQueryDsl::load::<edges::RequestId>(
                                    reader::bind(sql, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                if ids.is_empty() {
                                    break;
                                }
                                cursor = ids.last().map(|r| (r.received_at, r.record_id));
                                let sources = super::operations_projection::load_batch(
                                    &mut *conn,
                                    &ids.iter().map(|r| r.record_id).collect::<Vec<_>>(),
                                )
                                .await?;
                                for source in sources {
                                    edges.fold(&mut cells, &source, query.plan.selection, None)?;
                                }
                                if ids.len() < 500 {
                                    break;
                                }
                            }
                            reader::merge_period_totals(&mut cells, query.plan.selection.view)?;
                            Ok(cells
                                .into_iter()
                                .map(|((p, b, _), v)| ((p, b), v))
                                .collect())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn operations_complete_page_probe(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<StatisticsOperationsModelsPage, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        use diesel_async::AsyncConnection;
        query.validate()?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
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
                            let Some((sql, scope)) = page::query(&query)? else {
                                return Ok(StatisticsOperationsModelsPage {
                                    items: vec![],
                                    total: 0,
                                    page: query.page,
                                });
                            };
                            let rows = diesel_async::RunQueryDsl::load::<page::PageRow>(
                                reader::bind(sql, &scope),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let total = rows.first().map_or(0, |r| r.total);
                            let mut groups = Vec::new();
                            for row in rows {
                                match (row.group_kind, row.group_id) {
                                    (Some(kind), Some(id)) => {
                                        groups.push(grouping::decode(&kind, id)?)
                                    }
                                    (None, None) => {}
                                    _ => return Err(integrity("partial page identity")),
                                }
                            }
                            let all_groups = usize::try_from(total).ok() == Some(groups.len());
                            let mut values = reader::complete_buckets(
                                &mut *conn,
                                &query,
                                Some(&groups),
                                all_groups,
                                true,
                            )
                            .await?;
                            let mut names = std::collections::BTreeMap::new();
                            if let Some((sql, scope)) = page::labels(&query, &groups, all_groups)? {
                                let rows = diesel_async::RunQueryDsl::load::<page::LabelRow>(
                                    reader::bind(sql, &scope),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                for row in rows {
                                    names.insert(
                                        grouping::decode(&row.group_kind, row.group_id)?,
                                        row.name,
                                    );
                                }
                            }
                            let view = query.plan.selection.view;
                            let items = groups
                                .into_iter()
                                .map(|group| StatisticsOperationsModelRow {
                                    group,
                                    name: names.remove(&group).flatten(),
                                    current: values
                                        .remove(&(0, -1, Some(group)))
                                        .unwrap_or_else(|| StatisticsOperationsTotals::empty(view)),
                                    previous: query.plan.previous.map(|_| {
                                        values.remove(&(1, -1, Some(group))).unwrap_or_else(|| {
                                            StatisticsOperationsTotals::empty(view)
                                        })
                                    }),
                                })
                                .collect();
                            Ok(StatisticsOperationsModelsPage {
                                items,
                                total,
                                page: query.page,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    /// Read adapter used to prove complete-bucket decoding against source facts.
    pub async fn operations_complete_buckets_probe(
        database: &crate::runtime::DatabaseRuntime,
        query: StatisticsOperationsQuery,
    ) -> Result<Vec<((i64, i64), StatisticsOperationsTotals)>, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        use diesel_async::AsyncConnection;
        query.validate()?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let postgres =
                        matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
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
                            let mut cells =
                                reader::complete_buckets(&mut *conn, &query, None, false, true)
                                    .await?;
                            reader::merge_period_totals(&mut cells, query.plan.selection.view)?;
                            Ok(cells
                                .into_iter()
                                .map(|((p, b, _), v)| ((p, b), v))
                                .collect())
                        })
                        .await
                    })
                })
            })
            .await
    }

    /// Test adapter for actual bound SQL over compact stored dimensions.
    pub async fn operations_scope_probe(
        database: &crate::runtime::DatabaseRuntime,
        selection: cyder_domain::statistics::operations::OperationsSelection,
        range: cyder_domain::statistics::StatisticsRange,
        groups: bool,
    ) -> Result<i64, PersistenceError> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        use diesel::{
            QueryableByName,
            sql_types::{BigInt, Text},
        };
        #[derive(QueryableByName)]
        struct Count {
            #[diesel(sql_type=BigInt)]
            value: i64,
        }
        let scope = scope::Scope::keys(selection, range, 60_000, groups)?;
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models, {
                let sql=format!("SELECT COALESCE(CAST(SUM(r.success_count+r.error_count+r.cancelled_count) AS BIGINT),0) AS value FROM statistics_operations_key k JOIN statistics_operations_request r USING(row_key) WHERE {}",scope.predicate);
                let mut query=diesel::sql_query(sql).into_boxed();
                for value in scope.values {query=match value {scope::Bind::Number(v)=>query.bind::<BigInt,_>(v),scope::Bind::Text(v)=>query.bind::<Text,_>(v)};}
                diesel_async::RunQueryDsl::get_result::<Count>(query,&mut **conn).await.map(|r|r.value).map_err(PersistenceError::from)
            })
        })).await
    }
}
