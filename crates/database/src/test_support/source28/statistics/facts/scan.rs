//! One transaction, filtered keyset pages, finite child joins and exact folding.
use super::{
    FactSnapshot, PersistenceError, invalid,
    selection::{Bind, JOINS, Scope, SourceSelection},
    source,
    statement::Statement,
};
use crate::runtime::{
    DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute, query_read::QueryReadScope,
};
use cyder_domain::statistics::{StatisticsRange, operations::*};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

/// At most 32 requests, 256 components and 8192 quantity rows per page.
/// No result survives the callback or this transaction for reuse.
pub const FACT_REQUEST_PAGE_SIZE: usize = 32;

#[derive(Clone, Debug)]
pub struct FactReadPlan {
    pub selection: OperationsSelection,
    pub ranges: Vec<StatisticsRange>,
    pub group: Option<OperationsGroup>,
    pub(in crate::source28_statistics) groups: Option<Vec<OperationsGroup>>,
    lifetime: bool,
    lifetime_end: Option<i64>,
    owner: Option<i64>,
    #[cfg(any(test, feature = "test-support"))]
    test_page_size: Option<usize>,
    #[cfg(any(test, feature = "test-support"))]
    test_barrier: Option<FactReadBarrier>,
}
impl FactReadPlan {
    pub fn ranges(
        selection: OperationsSelection,
        ranges: Vec<StatisticsRange>,
    ) -> Result<Self, PersistenceError> {
        let plan = Self {
            selection,
            ranges,
            group: None,
            groups: None,
            lifetime: false,
            lifetime_end: None,
            owner: None,
            #[cfg(any(test, feature = "test-support"))]
            test_page_size: None,
            #[cfg(any(test, feature = "test-support"))]
            test_barrier: None,
        };
        plan.validate()?;
        Ok(plan)
    }
    /// Explicit lifetime scope; never replace it with the interactive range cap.
    pub fn lifetime(selection: OperationsSelection) -> Result<Self, PersistenceError> {
        let plan = Self {
            selection,
            ranges: vec![],
            group: None,
            groups: None,
            lifetime: true,
            lifetime_end: None,
            owner: None,
            #[cfg(any(test, feature = "test-support"))]
            test_page_size: None,
            #[cfg(any(test, feature = "test-support"))]
            test_barrier: None,
        };
        plan.validate()?;
        Ok(plan)
    }
    pub(in crate::source28_statistics) fn lifetime_until(
        selection: OperationsSelection,
        end: i64,
    ) -> Result<Self, PersistenceError> {
        if end < 0 {
            return Err(invalid("lifetime cutoff"));
        }
        let mut plan = Self::lifetime(selection)?;
        plan.lifetime_end = Some(end);
        Ok(plan)
    }
    pub fn for_user(mut self, user_id: i64) -> Result<Self, PersistenceError> {
        if user_id <= 0
            || self
                .selection
                .filters
                .user_id
                .is_some_and(|id| id != user_id)
        {
            return Err(invalid("personal owner mismatch"));
        }
        self.selection.filters.user_id = Some(user_id);
        self.owner = Some(user_id);
        self.validate()?;
        Ok(self)
    }
    pub(in crate::source28_statistics) fn validate(&self) -> Result<(), PersistenceError> {
        self.selection
            .validate()
            .map_err(|e| invalid(&e.to_string()))?;
        if self
            .owner
            .is_some_and(|id| self.selection.filters.user_id != Some(id))
        {
            return Err(invalid("personal owner mismatch"));
        }
        if (!self.lifetime && (self.ranges.is_empty() || self.ranges.len() > 2))
            || (self.lifetime && !self.ranges.is_empty())
            || self.ranges.iter().any(|r| {
                r.start_ms < 0
                    || r.end_ms < r.start_ms
                    || r.end_ms - r.start_ms
                        > cyder_domain::statistics::MAX_STATISTICS_RANGE_DAYS * 86_400_000
            })
        {
            return Err(invalid("fact ranges"));
        }
        SourceSelection::with_group(self.selection, self.group)?;
        Ok(())
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_pages(
        mut self,
        size: usize,
        barrier: Option<FactReadBarrier>,
    ) -> Result<Self, PersistenceError> {
        if !(1..=FACT_REQUEST_PAGE_SIZE).contains(&size) {
            return Err(invalid("test page size"));
        }
        self.test_page_size = Some(size);
        self.test_barrier = barrier;
        Ok(self)
    }
    fn page_size(&self) -> usize {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(size) = self.test_page_size {
            return size;
        }
        FACT_REQUEST_PAGE_SIZE
    }
    pub(in crate::source28_statistics) fn page(
        &self,
        cursor: Option<(i64, i64)>,
    ) -> Result<StatementPage, PersistenceError> {
        let mut scope = SourceSelection::with_group(self.selection, self.group)?.scope;
        let mut clauses = vec![scope.predicate];
        if let Some(groups) = &self.groups {
            if groups.len() > 100 || self.group.is_some() {
                return Err(invalid("selected groups"));
            }
            let components = SourceSelection::new(self.selection)?.component;
            let mut predicates = Vec::new();
            let mut physical = Vec::new();
            let mut logical = Vec::new();
            for group in groups {
                match (self.selection.grouping,*group) {
                    (OperationsGrouping::Physical,OperationsGroup::Physical(id)) if id>0 =>physical.push(id.to_string()),
                    (OperationsGrouping::Logical,OperationsGroup::Logical(id)) if id>0 =>logical.push(id.to_string()),
                    (_,OperationsGroup::Unknown)=>predicates.push(if self.selection.view==OperationsView::Request {
                        format!("NOT EXISTS (SELECT 1 FROM request_execution_component p WHERE p.request_record_id=r.record_id AND p.component_role='PRIMARY' AND p.model_id IS NOT NULL){}",if self.selection.grouping==OperationsGrouping::Logical {" AND r.logical_model_id IS NULL"} else {""})
                    } else {format!("{}EXISTS (SELECT 1 FROM request_execution_component e WHERE {components} AND e.model_id IS NULL)", if self.selection.grouping==OperationsGrouping::Logical {"r.logical_model_id IS NULL AND "} else {""})}),
                    (OperationsGrouping::Logical,OperationsGroup::PhysicalDirect)=>predicates.push(format!("r.logical_model_id IS NULL AND EXISTS (SELECT 1 FROM request_execution_component e WHERE {components} AND e.model_id IS NOT NULL)")),
                    _=>return Err(invalid("selected group identity")),
                }
            }
            if !physical.is_empty() {
                predicates.push(format!("EXISTS (SELECT 1 FROM request_execution_component e WHERE {components} AND e.model_id IN ({}))",physical.join(",")));
            }
            if !logical.is_empty() {
                predicates.push(format!("r.logical_model_id IN ({})", logical.join(",")));
            }
            clauses.push(if predicates.is_empty() {
                "1=0".into()
            } else {
                format!(
                    "({})",
                    predicates
                        .into_iter()
                        .map(|p| format!("({p})"))
                        .collect::<Vec<_>>()
                        .join(" OR ")
                )
            });
        }
        let mut number = |v: i64| {
            scope.values.push(Bind::Number(v));
            format!("${}", scope.values.len())
        };
        if !self.lifetime {
            clauses.push(format!(
                "({})",
                self.ranges
                    .iter()
                    .map(|r| format!(
                        "(r.received_at>={} AND r.received_at<{})",
                        number(r.start_ms),
                        number(r.end_ms)
                    ))
                    .collect::<Vec<_>>()
                    .join(" OR ")
            ));
        }
        if let Some(end) = self.lifetime_end {
            clauses.push(format!("r.received_at<{}", number(end)));
        }
        if let Some((at, id)) = cursor {
            let at = number(at);
            let id = number(id);
            clauses.push(format!(
                "(r.received_at>{at} OR (r.received_at={at} AND r.record_id>{id}))"
            ));
        }
        scope.predicate = clauses.join(" AND ");
        let sql = format!(
            "SELECT r.record_id,r.received_at FROM request_record r {JOINS} WHERE {} ORDER BY r.received_at,r.record_id LIMIT {}",
            scope.predicate,
            self.page_size()
        );
        Ok(StatementPage { sql, scope })
    }
}
pub(in crate::source28_statistics) struct StatementPage {
    pub(in crate::source28_statistics) sql: String,
    pub(in crate::source28_statistics) scope: Scope,
}
#[derive(QueryableByName)]
struct Id {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
    #[diesel(sql_type=BigInt)]
    received_at: i64,
}
/// Scope construction may introduce component parameters before a logical
/// group clause. Register all numbered names in order for SQLite's positional
/// binding, without interpolating values or joining a parameters relation.
pub(in crate::source28_statistics) fn bind<DB>(page: StatementPage) -> Statement<DB>
where
    DB: diesel::backend::Backend
        + diesel::backend::DieselReserveSpecialization
        + 'static
        + diesel::sql_types::HasSqlType<BigInt>
        + diesel::sql_types::HasSqlType<Text>,
    i64: diesel::serialize::ToSql<BigInt, DB>,
    String: diesel::serialize::ToSql<Text, DB>,
{
    let declarations = (1..=page.scope.values.len())
        .map(|i| format!("${i} AS p{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = if declarations.is_empty() {
        page.sql
    } else if let Some(rest) = page.sql.strip_prefix("WITH ") {
        format!("WITH bound_parameters AS (SELECT {declarations}), {rest}")
    } else {
        format!(
            "WITH bound_parameters AS (SELECT {declarations}) {}",
            page.sql
        )
    };
    let mut query = Statement::new(sql).uncached();
    for value in page.scope.values {
        query = match value {
            Bind::Number(v) => query.bind::<BigInt, _>(v),
            Bind::Text(v) => query.bind::<Text, _>(v),
        };
    }
    query
}

pub struct StatisticsFacts;
impl StatisticsFacts {
    pub async fn fold<A, F>(
        database: &DatabaseRuntime,
        plan: FactReadPlan,
        initial: A,
        fold: F,
    ) -> Result<A, PersistenceError>
    where
        A: Send + 'static,
        F: FnMut(&mut A, FactSnapshot) -> Result<(), PersistenceError> + Send + 'static,
    {
        Self::fold_workload(database, DatabaseWorkload::Foreground, plan, initial, fold).await
    }
    pub async fn fold_background<A, F>(
        database: &DatabaseRuntime,
        plan: FactReadPlan,
        initial: A,
        fold: F,
    ) -> Result<A, PersistenceError>
    where
        A: Send + 'static,
        F: FnMut(&mut A, FactSnapshot) -> Result<(), PersistenceError> + Send + 'static,
    {
        Self::fold_workload(database, DatabaseWorkload::Background, plan, initial, fold).await
    }
    async fn fold_workload<A, F>(
        database: &DatabaseRuntime,
        workload: DatabaseWorkload,
        plan: FactReadPlan,
        mut result: A,
        mut fold: F,
    ) -> Result<A, PersistenceError>
    where
        A: Send + 'static,
        F: FnMut(&mut A, FactSnapshot) -> Result<(), PersistenceError> + Send + 'static,
    {
        plan.validate()?;
        let budget_database = database.clone();
        database
            .run_db(workload, move |connection| {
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
                            fold_connection(conn, &budget_database, plan, result, fold).await
                        })
                        .await
                    })
                })
            })
            .await
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default, Debug)]
pub struct FactReadBarrier {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}
#[cfg(any(test, feature = "test-support"))]
impl FactReadBarrier {
    pub(in crate::source28_statistics) async fn pause(&self) {
        self.entered.notify_one();
        self.release.notified().await;
    }
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn selection() -> OperationsSelection {
        OperationsSelection {
            view: OperationsView::Request,
            grouping: OperationsGrouping::Physical,
            filters: OperationsFilters::default(),
            money_metric: OperationsMoneyMetric::Valuation,
        }
    }
    #[test]
    fn personal_owner_survives_plan_edits_and_lifetime_is_explicit() {
        let mut plan = FactReadPlan::lifetime(selection())
            .unwrap()
            .for_user(7)
            .unwrap();
        plan.selection.filters.user_id = Some(8);
        assert!(plan.validate().is_err());
        assert!(
            FactReadPlan::lifetime(selection())
                .unwrap()
                .for_user(0)
                .is_err()
        );
        assert!(FactReadPlan::ranges(selection(), vec![]).is_err());
        assert!(
            FactReadPlan::ranges(
                selection(),
                vec![StatisticsRange {
                    start_ms: 0,
                    end_ms: i64::MAX
                }]
            )
            .is_err()
        );
        assert!(FactReadPlan::lifetime(selection()).is_ok());
    }
}

pub(in crate::source28_statistics) async fn fold_connection<C, A, F>(
    conn: &mut C,
    database: &DatabaseRuntime,
    plan: FactReadPlan,
    mut result: A,
    mut fold: F,
) -> Result<A, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<BigInt>
        + diesel::sql_types::HasSqlType<Text>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>,
    i64: diesel::serialize::ToSql<BigInt, C::Backend>,
    String: diesel::serialize::ToSql<Text, C::Backend>,
    Id: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::HeaderRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchComponent:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchQuantity:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchIssue:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchUsd:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchAppend:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchWallet:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    source::batch::BatchAllocation:
        diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    A: Send,
    F: FnMut(&mut A, FactSnapshot) -> Result<(), PersistenceError> + Send,
{
    plan.validate()?;
    let mut cursor = None;
    #[cfg(any(test, feature = "test-support"))]
    let mut result_first_page = true;
    loop {
        QueryReadScope::check_current(database)?;
        crate::runtime::query_read::before_statement(conn).await?;
        let ids = diesel_async::RunQueryDsl::load::<Id>(bind(plan.page(cursor)?), &mut *conn)
            .await
            .map_err(PersistenceError::from)?;
        if ids.is_empty() {
            break;
        }
        cursor = ids.last().map(|r| (r.received_at, r.record_id));
        let count = ids.len();
        #[cfg(any(test, feature = "test-support"))]
        if result_first_page {
            if let Some(barrier) = &plan.test_barrier {
                barrier.entered.notify_one();
                barrier.release.notified().await;
            }
            result_first_page = false;
        }
        let sources = source::load_batch(
            conn,
            &ids.into_iter().map(|r| r.record_id).collect::<Vec<_>>(),
        )
        .await?;
        QueryReadScope::check_current(database)?;
        let _phase = crate::runtime::observation::DatabaseObservationScope::phase(
            crate::runtime::observation::DatabaseObservationPhase::Aggregate,
        );
        for source in sources {
            fold(&mut result, source)?;
        }
        if count < plan.page_size() {
            break;
        }
    }
    QueryReadScope::check_current(database)?;
    Ok(result)
}
