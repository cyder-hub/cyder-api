//! Prepared statement reuse for finite, internal statistics shapes.
//! Runtime values remain bound. Dynamic identity uses SQL plus bind metadata,
//! rather than one static query ID shared by different columns/tables.
use diesel::{
    backend::{Backend, DieselReserveSpecialization},
    query_builder::{AstPass, Query, QueryFragment, QueryId},
    result::QueryResult,
    serialize::ToSql,
    sql_types::{HasSqlType, Untyped},
};
use std::marker::PhantomData;

pub(crate) struct Statement<DB: Backend> {
    sql: String,
    binds: Vec<Box<dyn QueryFragment<DB> + Send>>,
    cacheable: bool,
}
impl<DB: Backend + 'static> Statement<DB> {
    pub(crate) fn new(sql: String) -> Self {
        Self {
            sql,
            binds: vec![],
            cacheable: true,
        }
    }
    pub(crate) fn uncached(mut self) -> Self {
        self.cacheable = false;
        self
    }
    pub(crate) fn bind<ST: 'static, V: ToSql<ST, DB> + Send + 'static>(mut self, value: V) -> Self
    where
        DB: HasSqlType<ST> + DieselReserveSpecialization,
    {
        self.binds.push(Box::new(Bind::<V, ST> {
            value,
            marker: PhantomData,
        }));
        self
    }
}
struct Bind<V, ST> {
    value: V,
    marker: PhantomData<fn() -> ST>,
}
impl<DB, V, ST> QueryFragment<DB> for Bind<V, ST>
where
    DB: Backend + HasSqlType<ST> + DieselReserveSpecialization,
    V: ToSql<ST, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        out.push_bind_param_value_only(&self.value)
    }
}
impl<DB: Backend> QueryFragment<DB> for Statement<DB> {
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        if !self.cacheable {
            out.unsafe_to_cache_prepared();
        }
        out.push_sql(&self.sql);
        for value in &self.binds {
            value.walk_ast(out.reborrow())?;
        }
        Ok(())
    }
}
impl<DB: Backend> QueryId for Statement<DB> {
    type QueryId = ();
    const HAS_STATIC_QUERY_ID: bool = false;
}
impl<DB: Backend> Query for Statement<DB> {
    type SqlType = Untyped;
}
impl<DB: Backend, C> diesel::RunQueryDsl<C> for Statement<DB> {}
