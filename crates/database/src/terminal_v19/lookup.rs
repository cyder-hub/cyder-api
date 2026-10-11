//! Two fixed native lookups. Prepared statements retain only the SQL and its
//! fixed bind metadata; request and owner values are borrowed per execution.
use diesel::{
    backend::{Backend, DieselReserveSpecialization},
    query_builder::{AstPass, Query, QueryFragment, QueryId},
    result::QueryResult,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text, Untyped},
};

pub(crate) struct Receipt<'a> {
    request_id: &'a str,
}
impl<'a> Receipt<'a> {
    pub(crate) fn new(request_id: &'a str) -> Self {
        Self { request_id }
    }
}
impl QueryId for Receipt<'_> {
    type QueryId = Receipt<'static>;
    const HAS_STATIC_QUERY_ID: bool = true;
}
impl Query for Receipt<'_> {
    type SqlType = Untyped;
}
impl<C> diesel::RunQueryDsl<C> for Receipt<'_> {}
impl<DB> QueryFragment<DB> for Receipt<'_>
where
    DB: Backend + HasSqlType<Text> + DieselReserveSpecialization,
    str: ToSql<Text, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        out.push_sql("SELECT r.evidence_content_sha256,d.context_sha256 AS diagnostic_context_sha256 FROM request_record r LEFT JOIN request_diagnostic_context d ON d.request_record_id=r.record_id WHERE r.request_id=$1");
        out.push_bind_param_value_only::<Text, _>(&self.request_id)
    }
}

pub(crate) struct Owner<'a> {
    user_id: i64,
    username: &'a str,
    api_key_id: i64,
    account_id: Option<i64>,
}
impl<'a> Owner<'a> {
    pub(crate) fn new(
        user_id: i64,
        username: &'a str,
        api_key_id: i64,
        account_id: Option<i64>,
    ) -> Self {
        Self {
            user_id,
            username,
            api_key_id,
            account_id,
        }
    }
}
impl QueryId for Owner<'_> {
    type QueryId = Owner<'static>;
    const HAS_STATIC_QUERY_ID: bool = true;
}
impl Query for Owner<'_> {
    type SqlType = Untyped;
}
impl<C> diesel::RunQueryDsl<C> for Owner<'_> {}
impl<DB> QueryFragment<DB> for Owner<'_>
where
    DB: Backend + HasSqlType<BigInt> + HasSqlType<Text> + DieselReserveSpecialization,
    i64: ToSql<BigInt, DB>,
    str: ToSql<Text, DB>,
{
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, DB>) -> QueryResult<()> {
        out.push_sql("SELECT u.id AS id FROM users u JOIN api_key k ON k.user_id=u.id JOIN credit_account a ON a.user_id=u.id WHERE u.id=$1 AND u.username=$2 AND k.id=$3 AND ($4 IS NULL OR a.id=$4)");
        out.push_bind_param_value_only::<BigInt, _>(&self.user_id)?;
        out.push_bind_param_value_only::<Text, _>(&self.username)?;
        out.push_bind_param_value_only::<BigInt, _>(&self.api_key_id)?;
        out.push_bind_param_value_only::<Nullable<BigInt>, _>(&self.account_id)
    }
}
