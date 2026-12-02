use cyder_domain::sensitive_content::SensitiveContentSummary;
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Clone, Debug)]
pub struct PreparedSensitiveContentSummary {
    pub payload: String,
}
#[derive(Debug, Error)]
pub enum SensitiveSummaryRepositoryError {
    #[error("sensitive request summary is invalid or inconsistent")]
    Invalid,
    #[error("sensitive request summary database operation failed")]
    Persistence(#[from] PersistenceError),
}
impl From<diesel::result::Error> for SensitiveSummaryRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}
impl PreparedSensitiveContentSummary {
    pub fn try_new(
        summary: &SensitiveContentSummary,
    ) -> Result<Self, SensitiveSummaryRepositoryError> {
        if !summary.has_rule_hits() {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        Ok(Self {
            payload: summary
                .canonical_payload()
                .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?,
        })
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.payload.len()
    }
    pub fn validate(&self) -> Result<SensitiveContentSummary, SensitiveSummaryRepositoryError> {
        let summary = SensitiveContentSummary::decode(&self.payload)
            .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?;
        if !summary.has_rule_hits() {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        Ok(summary)
    }
}

#[derive(QueryableByName)]
struct SummaryRow {
    #[diesel(sql_type = Text)]
    summary_payload: String,
}

pub struct SensitiveSummaryRepository;
impl SensitiveSummaryRepository {
    pub async fn load_by_request_id(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<Option<SensitiveContentSummary>, SensitiveSummaryRepositoryError> {
        let row = database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<SummaryRow>(diesel::sql_query("SELECT s.summary_payload FROM request_sensitive_content_summary s JOIN request_record r ON r.record_id=s.request_record_id WHERE r.request_id=$1").bind::<Text,_>(request_id), &mut **conn).await.optional().map_err(SensitiveSummaryRepositoryError::from)
            })
        })).await?;
        row.map(|r| {
            PreparedSensitiveContentSummary {
                payload: r.summary_payload,
            }
            .validate()
        })
        .transpose()
    }

    /// Caller owns the request graph transaction; no independent adjunct writer.
    pub async fn insert_in_transaction<C>(
        conn: &mut C,
        record_id: i64,
        prepared: &PreparedSensitiveContentSummary,
    ) -> Result<(), SensitiveSummaryRepositoryError>
    where
        C: diesel_async::AsyncConnection + Send,
        for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
        C::Backend: DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
        i64: ToSql<BigInt, C::Backend>,
        str: ToSql<Text, C::Backend>,
    {
        prepared.validate()?;
        if record_id <= 0 {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO request_sensitive_content_summary(request_record_id,summary_payload) VALUES($1,$2)")
            .bind::<BigInt,_>(record_id).bind::<Text,_>(&prepared.payload), conn).await?;
        Ok(())
    }
}
