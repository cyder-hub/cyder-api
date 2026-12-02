use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Text},
};
use thiserror::Error;

use crate::{
    StoredSecretEnvelope,
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredSensitivePolicy {
    pub user_id: i64,
    pub policy_revision: i64,
    pub secret: StoredSecretEnvelope,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug)]
pub struct SensitivePolicyWrite {
    pub user_id: i64,
    pub expected_revision: i64,
    pub secret: StoredSecretEnvelope,
    pub now_ms: i64,
}

#[derive(Debug, Error)]
pub enum SensitivePolicyRepositoryError {
    #[error("sensitive policy revision conflict")]
    RevisionConflict,
    #[error("sensitive policy identity or envelope is invalid")]
    Invalid,
    #[error("sensitive policy database operation failed")]
    Persistence(#[from] PersistenceError),
}
impl From<diesel::result::Error> for SensitivePolicyRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

#[derive(QueryableByName)]
pub(crate) struct SensitivePolicyRow {
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = BigInt)]
    pub policy_revision: i64,
    #[diesel(sql_type = Binary)]
    pub ciphertext: Vec<u8>,
    #[diesel(sql_type = Binary)]
    pub nonce: Vec<u8>,
    #[diesel(sql_type = Text)]
    pub key_fingerprint: String,
    #[diesel(sql_type = BigInt)]
    pub created_at: i64,
    #[diesel(sql_type = BigInt)]
    pub updated_at: i64,
}
impl SensitivePolicyRow {
    pub(crate) fn decode(self) -> Result<StoredSensitivePolicy, SensitivePolicyRepositoryError> {
        let secret = StoredSecretEnvelope::new(self.ciphertext, self.nonce, self.key_fingerprint);
        if self.user_id <= 0
            || self.policy_revision <= 0
            || self.created_at < 0
            || self.updated_at < self.created_at
        {
            return Err(SensitivePolicyRepositoryError::Invalid);
        }
        validate_envelope(&secret)?;
        Ok(StoredSensitivePolicy {
            user_id: self.user_id,
            policy_revision: self.policy_revision,
            secret,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}
pub(crate) fn validate_envelope(
    secret: &StoredSecretEnvelope,
) -> Result<(), SensitivePolicyRepositoryError> {
    if secret.ciphertext().len() < 16
        || secret.nonce().len() != 24
        || secret.key_fingerprint().len() != 64
        || !secret
            .key_fingerprint()
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(SensitivePolicyRepositoryError::Invalid);
    }
    Ok(())
}

pub struct SensitivePolicyRepository;
impl SensitivePolicyRepository {
    pub async fn load(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<Option<StoredSensitivePolicy>, SensitivePolicyRepositoryError> {
        if user_id <= 0 {
            return Err(SensitivePolicyRepositoryError::Invalid);
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let row = async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<SensitivePolicyRow>(diesel::sql_query("SELECT user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at FROM user_sensitive_content_policy WHERE user_id=$1").bind::<BigInt,_>(user_id), &mut **conn).await.optional()
            })?;
            row.map(SensitivePolicyRow::decode).transpose()
        })).await
    }

    /// One SQL statement provides CAS and returns this exact committed version.
    /// A read after writing would let a competing save substitute another row.
    pub async fn compare_and_swap(
        database: &DatabaseRuntime,
        input: SensitivePolicyWrite,
    ) -> Result<StoredSensitivePolicy, SensitivePolicyRepositoryError> {
        if input.user_id <= 0 || input.expected_revision < 0 || input.now_ms < 0 {
            return Err(SensitivePolicyRepositoryError::Invalid);
        }
        validate_envelope(&input.secret)?;
        let next = input
            .expected_revision
            .checked_add(1)
            .ok_or(SensitivePolicyRepositoryError::RevisionConflict)?;
        let sql = if input.expected_revision == 0 {
            "INSERT INTO user_sensitive_content_policy(user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$6) ON CONFLICT(user_id) DO NOTHING RETURNING user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at"
        } else {
            "UPDATE user_sensitive_content_policy SET policy_revision=$1,ciphertext=$2,nonce=$3,key_fingerprint=$4,updated_at=$5 WHERE user_id=$6 AND policy_revision=$7 RETURNING user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at"
        };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        if input.expected_revision == 0 {
                            let query = diesel::sql_query(sql)
                                .bind::<BigInt, _>(input.user_id)
                                .bind::<BigInt, _>(next)
                                .bind::<Binary, _>(input.secret.ciphertext())
                                .bind::<Binary, _>(input.secret.nonce())
                                .bind::<Text, _>(input.secret.key_fingerprint())
                                .bind::<BigInt, _>(input.now_ms);
                            diesel_async::RunQueryDsl::get_result::<SensitivePolicyRow>(
                                query,
                                &mut **conn,
                            )
                            .await
                            .optional()
                        } else {
                            let query = diesel::sql_query(sql)
                                .bind::<BigInt, _>(next)
                                .bind::<Binary, _>(input.secret.ciphertext())
                                .bind::<Binary, _>(input.secret.nonce())
                                .bind::<Text, _>(input.secret.key_fingerprint())
                                .bind::<BigInt, _>(input.now_ms)
                                .bind::<BigInt, _>(input.user_id)
                                .bind::<BigInt, _>(input.expected_revision);
                            diesel_async::RunQueryDsl::get_result::<SensitivePolicyRow>(
                                query,
                                &mut **conn,
                            )
                            .await
                            .optional()
                        }
                    })?;
                    row.ok_or(SensitivePolicyRepositoryError::RevisionConflict)?
                        .decode()
                })
            })
            .await
    }
}
