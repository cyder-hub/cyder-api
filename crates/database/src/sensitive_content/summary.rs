use cyder_domain::{canonical::ContentDigest, sensitive_content::SensitiveContentSummaryV1};
use diesel::{
    OptionalExtension, QueryableByName,
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, Binary, HasSqlType, Integer, Text},
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Clone, Debug)]
pub struct PreparedSensitiveContentSummaryV1 {
    pub schema_version: i32,
    pub payload: String,
    pub digest: Vec<u8>,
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
impl PreparedSensitiveContentSummaryV1 {
    pub fn try_new(
        summary: &SensitiveContentSummaryV1,
    ) -> Result<Self, SensitiveSummaryRepositoryError> {
        if !summary.has_rule_hits() {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        Ok(Self {
            schema_version: i32::try_from(summary.schema_version())
                .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?,
            payload: summary
                .canonical_payload()
                .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?,
            digest: summary
                .content_digest()
                .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?
                .as_bytes()
                .to_vec(),
        })
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.payload.len()
    }
    pub fn validate(&self) -> Result<SensitiveContentSummaryV1, SensitiveSummaryRepositoryError> {
        let summary = decode(&self.payload, &self.digest)?;
        if i64::from(self.schema_version) != i64::from(summary.schema_version())
            || !summary.has_rule_hits()
        {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        Ok(summary)
    }
}

#[derive(QueryableByName)]
struct SummaryRow {
    #[diesel(sql_type = Integer)]
    schema_version: i32,
    #[diesel(sql_type = Text)]
    summary_payload: String,
    #[diesel(sql_type = Binary)]
    summary_sha256: Vec<u8>,
}

#[derive(QueryableByName)]
pub(crate) struct DigestRow {
    #[diesel(sql_type = Binary)]
    summary_sha256: Vec<u8>,
}

pub struct SensitiveSummaryRepository;
impl SensitiveSummaryRepository {
    pub(crate) async fn digest_in_transaction<C>(
        conn: &mut C,
        request_id: &str,
    ) -> Result<Option<Vec<u8>>, SensitiveSummaryRepositoryError>
    where
        C: diesel_async::AsyncConnection + Send,
        for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
        C::Backend: 'static + DieselReserveSpecialization + HasSqlType<Text> + HasSqlType<Binary>,
        str: ToSql<Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<Binary, C::Backend>,
        DigestRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    {
        diesel_async::RunQueryDsl::get_result::<DigestRow>(
            diesel::sql_query("SELECT s.summary_sha256 FROM request_sensitive_content_summary s JOIN request_record r ON r.record_id=s.request_record_id WHERE r.request_id=$1")
                .bind::<Text,_>(request_id), conn,
        ).await.optional().map(|row|row.map(|row|row.summary_sha256)).map_err(SensitiveSummaryRepositoryError::from)
    }
    pub async fn load_by_request_id(
        database: &DatabaseRuntime,
        request_id: String,
    ) -> Result<Option<SensitiveContentSummaryV1>, SensitiveSummaryRepositoryError> {
        let row = database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<SummaryRow>(diesel::sql_query("SELECT s.schema_version,s.summary_payload,s.summary_sha256 FROM request_sensitive_content_summary s JOIN request_record r ON r.record_id=s.request_record_id WHERE r.request_id=$1").bind::<Text,_>(request_id), &mut **conn).await.optional().map_err(SensitiveSummaryRepositoryError::from)
            })
        })).await?;
        row.map(|r| {
            PreparedSensitiveContentSummaryV1 {
                schema_version: r.schema_version,
                payload: r.summary_payload,
                digest: r.summary_sha256,
            }
            .validate()
        })
        .transpose()
    }

    /// Caller supplies its already-open request graph transaction. There is no
    /// standalone write entrypoint or independent adjunct persistence worker.
    pub async fn insert_in_transaction<C>(
        conn: &mut C,
        record_id: i64,
        prepared: &PreparedSensitiveContentSummaryV1,
    ) -> Result<(), SensitiveSummaryRepositoryError>
    where
        C: diesel_async::AsyncConnection + Send,
        for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
        C::Backend: DieselReserveSpecialization
            + HasSqlType<BigInt>
            + HasSqlType<Integer>
            + HasSqlType<Binary>
            + HasSqlType<Text>,
        i64: ToSql<BigInt, C::Backend>,
        i32: ToSql<Integer, C::Backend>,
        str: ToSql<Text, C::Backend>,
        Vec<u8>: ToSql<Binary, C::Backend>,
    {
        prepared.validate()?;
        if record_id <= 0 {
            return Err(SensitiveSummaryRepositoryError::Invalid);
        }
        diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO request_sensitive_content_summary(request_record_id,schema_version,summary_payload,summary_sha256) VALUES($1,$2,$3,$4)")
            .bind::<BigInt,_>(record_id).bind::<Integer,_>(prepared.schema_version).bind::<Text,_>(&prepared.payload).bind::<Binary,_>(&prepared.digest), conn).await?;
        Ok(())
    }
}
fn decode(
    payload: &str,
    digest: &[u8],
) -> Result<SensitiveContentSummaryV1, SensitiveSummaryRepositoryError> {
    let summary = SensitiveContentSummaryV1::decode(payload)
        .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?;
    let stored = ContentDigest::try_from_slice(digest)
        .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?;
    if summary
        .content_digest()
        .map_err(|_| SensitiveSummaryRepositoryError::Invalid)?
        != stored
    {
        return Err(SensitiveSummaryRepositoryError::Invalid);
    }
    Ok(summary)
}
