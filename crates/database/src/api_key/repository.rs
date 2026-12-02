use super::*;
use crate::{
    DbResult,
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::api_key::ApiKey;

const KEY_CURRENT_SELECT: &str = "SELECT k.id,k.user_id,c.id AS credential_id,k.revision,c.api_key_hash,c.key_mask,k.name,k.description,k.is_enabled,k.expires_at,k.revoked_at,k.created_at,k.updated_at FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL";

#[derive(diesel::QueryableByName)]
struct CurrentApiKeyDb {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    user_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    credential_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    revision: i64,
    #[diesel(sql_type=diesel::sql_types::Text)]
    api_key_hash: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    key_mask: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    name: String,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    description: Option<String>,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    is_enabled: bool,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    revoked_at: Option<i64>,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    created_at: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    updated_at: i64,
}
impl CurrentApiKeyDb {
    fn from_db(self) -> ApiKey {
        ApiKey {
            id: self.id,
            user_id: self.user_id,
            credential_id: self.credential_id,
            revision: self.revision,
            api_key_hash: self.api_key_hash,
            key_mask: self.key_mask,
            name: self.name,
            description: self.description,
            is_enabled: self.is_enabled,
            expires_at: self.expires_at,
            revoked_at: self.revoked_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(diesel::QueryableByName)]
struct CurrentRevealMetadata {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    ciphertext: bool,
    #[diesel(sql_type=diesel::sql_types::Bool)]
    nonce: bool,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    fingerprint: Option<String>,
}
#[derive(diesel::QueryableByName)]
struct CurrentStoredCredential {
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    credential_id: i64,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    revision: i64,
    #[diesel(sql_type=diesel::sql_types::Text)]
    name: String,
    #[diesel(sql_type=diesel::sql_types::Text)]
    key_mask: String,
    #[diesel(sql_type=diesel::sql_types::BigInt)]
    updated_at: i64,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    secret_key_fingerprint: Option<String>,
}

pub struct ApiKeyRepository;

impl ApiKeyRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn secret_tuple_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<(Option<Vec<u8>>, Option<Vec<u8>>, Option<String>)> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::first(
                            api_key_credential::table
                                .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                .filter(api_key_credential::dsl::revoked_at.is_null())
                                .select((
                                    api_key_credential::dsl::secret_ciphertext,
                                    api_key_credential::dsl::secret_nonce,
                                    api_key_credential::dsl::secret_key_fingerprint,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_secret_fingerprint_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
        fingerprint: String,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key_credential::table
                                    .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                    .filter(api_key_credential::dsl::revoked_at.is_null()),
                            )
                            .set(
                                api_key_credential::dsl::secret_key_fingerprint
                                    .eq(Some(fingerprint)),
                            ),
                            &mut **conn,
                        )
                        .await
                        .map(|_| ())
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_secret_ciphertext_for_test(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<()> {
        let mut tuple = Self::secret_tuple_for_test(database, id_value).await?;
        let ciphertext = tuple
            .0
            .as_mut()
            .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
        let first = ciphertext
            .first_mut()
            .ok_or(PersistenceError::ApiKeySecretUnavailable)?;
        *first ^= 1;
        let ciphertext = tuple.0;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                api_key_credential::table
                                    .filter(api_key_credential::dsl::api_key_id.eq(id_value))
                                    .filter(api_key_credential::dsl::revoked_at.is_null()),
                            )
                            .set(api_key_credential::dsl::secret_ciphertext.eq(ciphertext)),
                            &mut **conn,
                        )
                        .await
                        .map(|_| ())
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn list_reveal_metadata(
        database: &DatabaseRuntime,
    ) -> DbResult<Vec<ApiKeyRevealMetadata>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let rows=diesel_async::RunQueryDsl::load::<CurrentRevealMetadata>(diesel::sql_query("SELECT k.id,c.secret_ciphertext IS NOT NULL AS ciphertext,c.secret_nonce IS NOT NULL AS nonce,c.secret_key_fingerprint AS fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.revoked_at IS NULL"),&mut **conn).await.map(|rows|rows.into_iter().map(|r|(r.id,r.ciphertext,r.nonce,r.fingerprint)).collect::<Vec<_>>())
                        .map_err(PersistenceError::from)?;
                        Ok(rows
                            .into_iter()
                            .map(|(id, ciphertext, nonce, fingerprint)| {
                                ApiKeyRevealMetadata {
                                    id,
                                    secret_tuple_complete: ciphertext
                                        && nonce
                                        && fingerprint.is_some(),
                                    secret_key_fingerprint: fingerprint,
                                }
                            })
                            .collect())
                    })
                })
            })
            .await
    }

    pub async fn get_reveal_metadata(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyRevealMetadata> {
        database.run_db(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            async_db_execute!(connection as conn,no_models,{
                let row=diesel_async::RunQueryDsl::get_result::<CurrentRevealMetadata>(diesel::sql_query("SELECT k.id,c.secret_ciphertext IS NOT NULL AS ciphertext,c.secret_nonce IS NOT NULL AS nonce,c.secret_key_fingerprint AS fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.id=$1 AND k.revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id_value),&mut **conn).await.map_err(PersistenceError::from)?;
                Ok(ApiKeyRevealMetadata{id:row.id,secret_tuple_complete:row.ciphertext&&row.nonce&&row.fingerprint.is_some(),secret_key_fingerprint:row.fingerprint})
            })
        })).await
    }

    pub async fn get_stored_secret(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> DbResult<ApiKeyStoredSecret> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let row=diesel_async::RunQueryDsl::get_result::<CurrentStoredCredential>(diesel::sql_query("SELECT k.id,c.id AS credential_id,k.revision,k.name,c.key_mask,k.updated_at,c.secret_ciphertext,c.secret_nonce,c.secret_key_fingerprint FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.id=$1 AND k.revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id_value),&mut **conn).await.map_err(PersistenceError::from)?;
                        let envelope=StoredSecretEnvelope::try_from_optional_parts(row.secret_ciphertext,row.secret_nonce,row.secret_key_fingerprint)
                            .ok().flatten().ok_or(PersistenceError::ApiKeySecretUnavailable)?;
                        Ok(ApiKeyStoredSecret{id:row.id,credential_id:row.credential_id,revision:row.revision,name:row.name,key_mask:row.key_mask,updated_at:row.updated_at,envelope})
                    })
                })
            })
            .await
    }

    pub async fn list_all_active(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        load_keys(database, true).await
    }

    pub async fn list_all_undeleted(database: &DatabaseRuntime) -> DbResult<Vec<ApiKey>> {
        load_keys(database, false).await
    }

    pub async fn get_by_id(database: &DatabaseRuntime, id_value: i64) -> DbResult<ApiKey> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<CurrentApiKeyDb>(
                            diesel::sql_query(format!(
                                "{KEY_CURRENT_SELECT} WHERE k.id=$1 AND k.revoked_at IS NULL"
                            ))
                            .bind::<diesel::sql_types::BigInt, _>(id_value),
                            &mut **conn,
                        )
                        .await
                        .map(CurrentApiKeyDb::from_db)
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn get_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<Option<ApiKey>> {
        let hash = api_key_hash_value.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<CurrentApiKeyDb>(
                            diesel::sql_query(format!(
                                "{KEY_CURRENT_SELECT} WHERE c.api_key_hash=$1 AND k.revoked_at IS NULL"
                            ))
                            .bind::<diesel::sql_types::Text, _>(hash),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map(|row| row.map(CurrentApiKeyDb::from_db))
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
    }

    pub async fn get_active_by_hash(
        database: &DatabaseRuntime,
        api_key_hash_value: &str,
    ) -> DbResult<Option<ApiKey>> {
        let now = chrono::Utc::now().timestamp_millis();
        Ok(Self::get_by_hash(database, api_key_hash_value)
            .await?
            .filter(|row| {
                row.revoked_at.is_none()
                    && row.is_enabled
                    && row.expires_at.is_none_or(|expires_at| expires_at > now)
            }))
    }
}

async fn load_keys(database: &DatabaseRuntime, active_only: bool) -> DbResult<Vec<ApiKey>> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let now=chrono::Utc::now().timestamp_millis();
                    let sql=format!("{KEY_CURRENT_SELECT} WHERE k.revoked_at IS NULL AND (NOT $1 OR (k.is_enabled AND (k.expires_at IS NULL OR k.expires_at>$2))) ORDER BY k.created_at DESC");
                    diesel_async::RunQueryDsl::load::<CurrentApiKeyDb>(diesel::sql_query(sql).bind::<diesel::sql_types::Bool,_>(active_only).bind::<diesel::sql_types::BigInt,_>(now),&mut **conn)
                    .await
                    .map(|rows| rows.into_iter().map(CurrentApiKeyDb::from_db).collect())
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
}
