//! Prepared plans for the native writer's finite literal SQL statements.
//! Bind values stay in the per-call stack; the cache key is SQL and backend
//! metadata, never a shared static ID for different statements.
use diesel::{
    backend::{Backend, DieselReserveSpecialization},
    query_builder::{AstPass, Query, QueryFragment, QueryId},
    result::QueryResult,
    serialize::ToSql,
    sql_types::{HasSqlType, Untyped},
};
use std::marker::PhantomData;

pub(crate) struct Statement {
    sql: &'static str,
}
impl Statement {
    pub(crate) fn new(sql: &'static str) -> Self {
        Self { sql }
    }
    pub(crate) fn bind<ST, V>(self, value: V) -> Bound<Self, V, ST> {
        Bound {
            query: self,
            value,
            marker: PhantomData,
        }
    }
}
pub(crate) struct Bound<Q, V, ST> {
    query: Q,
    value: V,
    marker: PhantomData<fn() -> ST>,
}
impl<Q, V, ST> Bound<Q, V, ST> {
    pub(crate) fn bind<NST, NV>(self, value: NV) -> Bound<Self, NV, NST> {
        Bound {
            query: self,
            value,
            marker: PhantomData,
        }
    }
}
impl<DB: Backend> QueryFragment<DB> for Statement {
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        out.push_sql(self.sql);
        Ok(())
    }
}
impl<DB, Q, V, ST> QueryFragment<DB> for Bound<Q, V, ST>
where
    DB: Backend + HasSqlType<ST> + DieselReserveSpecialization,
    Q: QueryFragment<DB>,
    V: ToSql<ST, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        self.query.walk_ast(out.reborrow())?;
        out.push_bind_param_value_only::<ST, _>(&self.value)
    }
}
impl QueryId for Statement {
    type QueryId = ();
    const HAS_STATIC_QUERY_ID: bool = false;
}
impl<Q, V, ST> QueryId for Bound<Q, V, ST> {
    type QueryId = ();
    const HAS_STATIC_QUERY_ID: bool = false;
}
impl Query for Statement {
    type SqlType = Untyped;
}
impl<Q, V, ST> Query for Bound<Q, V, ST> {
    type SqlType = Untyped;
}
impl<C> diesel::RunQueryDsl<C> for Statement {}
impl<C, Q, V, ST> diesel::RunQueryDsl<C> for Bound<Q, V, ST> {}
