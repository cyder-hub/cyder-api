use super::{StartupDatabaseBackend, StartupDatabaseConnection};
use crate::error::PersistenceError;
use crate::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState,
};
use diesel::{
    Connection, PgConnection, QueryableByName, SqliteConnection,
    sql_types::{BigInt, Binary, Nullable, Text},
};

type RawDownstreamSecret = (i64, Option<Vec<u8>>, Option<Vec<u8>>, Option<String>);
type RawProviderSecret = (
    i64,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
);

pub struct StoredDownstreamSecret {
    pub id: i64,
    pub secret: StoredSecretEnvelopeState,
}
pub struct StoredProviderSecret {
    pub id: i64,
    pub provider_id: i64,
    pub revision: i64,
    pub secret: StoredProviderSecretEnvelopeState,
}
pub struct StoredUserTotpSecret {
    pub user_id: i64,
    pub secret: StoredSecretEnvelopeState,
    pub key_fingerprint_hint: Option<String>,
    pub last_accepted_step: i64,
    pub enabled_at: i64,
}
#[derive(QueryableByName)]
struct UserTotpSecretRow {
    #[diesel(sql_type=BigInt)]
    user_id: i64,
    #[diesel(sql_type=Nullable<Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type=Nullable<Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type=Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
    #[diesel(sql_type=BigInt)]
    last_accepted_step: i64,
    #[diesel(sql_type=BigInt)]
    enabled_at: i64,
}
pub struct DownstreamSecretRotation {
    pub id: i64,
    pub expected: StoredSecretEnvelope,
    pub replacement: StoredSecretEnvelope,
}
pub struct UserTotpSecretRotation {
    pub user_id: i64,
    pub expected: StoredSecretEnvelope,
    pub expected_last_accepted_step: i64,
    pub expected_enabled_at: i64,
    pub replacement: StoredSecretEnvelope,
}
pub struct ProviderSecretRotation {
    pub id: i64,
    pub provider_id: i64,
    pub expected_revision: i64,
    pub expected: StoredProviderSecretEnvelope,
    pub replacement: StoredProviderSecretEnvelope,
}
#[derive(Debug)]
pub struct SensitivePolicySecretRotation {
    pub user_id: i64,
    pub policy_revision: i64,
    pub expected: StoredSecretEnvelope,
    pub replacement: StoredSecretEnvelope,
}
enum StartupSecretTransaction<'a> {
    Postgres(&'a mut PgConnection),
    Sqlite(&'a mut SqliteConnection),
}

pub struct StartupSecretStore<'a> {
    transaction: StartupSecretTransaction<'a>,
}

#[derive(Debug)]
pub enum StartupSecretTransactionError<E> {
    Persistence(PersistenceError),
    Operation(E),
}

impl<E> From<PersistenceError> for StartupSecretTransactionError<E> {
    fn from(error: PersistenceError) -> Self {
        Self::Persistence(error)
    }
}

impl<E> From<diesel::result::Error> for StartupSecretTransactionError<E> {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

macro_rules! startup_secret_execute {
    ($store:expr, $conn:ident, no_models, $block:block) => {{
        match &mut $store.transaction {
            StartupSecretTransaction::Postgres($conn) => {
                use diesel::prelude::*;
                $block
            }
            StartupSecretTransaction::Sqlite($conn) => {
                use diesel::prelude::*;
                $block
            }
        }
    }};
    ($store:expr, $conn:ident, $block:block) => {{
        match &mut $store.transaction {
            StartupSecretTransaction::Postgres($conn) => {
                use crate::_postgres_schema::*;
                use diesel::prelude::*;
                $block
            }
            StartupSecretTransaction::Sqlite($conn) => {
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
                $block
            }
        }
    }};
}

pub fn with_startup_secret_transaction<T, E>(
    connection: &mut StartupDatabaseConnection,
    operation: impl FnOnce(&mut StartupSecretStore<'_>) -> Result<T, StartupSecretTransactionError<E>>,
) -> Result<T, StartupSecretTransactionError<E>> {
    let mut operation = Some(operation);
    match connection.backend_mut() {
        StartupDatabaseBackend::Postgres(connection) => connection.transaction(|connection| {
            let mut store = StartupSecretStore {
                transaction: StartupSecretTransaction::Postgres(connection),
            };
            operation
                .take()
                .expect("startup secret transaction operation should run once")(
                &mut store
            )
        }),
        StartupDatabaseBackend::Sqlite(connection) => connection.transaction(|connection| {
            let mut store = StartupSecretStore {
                transaction: StartupSecretTransaction::Sqlite(connection),
            };
            operation
                .take()
                .expect("startup secret transaction operation should run once")(
                &mut store
            )
        }),
    }
}

impl StartupSecretStore<'_> {
    pub fn load_sensitive_content_policies_after(
        &mut self,
        last_user_id: i64,
    ) -> Result<Vec<crate::sensitive_content::StoredSensitivePolicy>, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let rows = diesel::sql_query("SELECT user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at FROM user_sensitive_content_policy WHERE user_id>$1 ORDER BY user_id LIMIT 16")
                .bind::<BigInt,_>(last_user_id).load::<crate::sensitive_content::SensitivePolicyRow>(&mut **connection).map_err(PersistenceError::from)?;
            rows.into_iter()
                .map(|row| {
                    row.decode().map_err(|_| {
                        PersistenceError::DatabaseFatal(Some(
                            "Saved sensitive policy envelope is invalid".into(),
                        ))
                    })
                })
                .collect()
        })
    }

    pub fn load_sensitive_content_policies(
        &mut self,
    ) -> Result<Vec<crate::sensitive_content::StoredSensitivePolicy>, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let rows = diesel::sql_query("SELECT user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at FROM user_sensitive_content_policy ORDER BY user_id")
                .load::<crate::sensitive_content::SensitivePolicyRow>(&mut **connection).map_err(PersistenceError::from)?;
            rows.into_iter()
                .map(|row| {
                    row.decode().map_err(|_| {
                        PersistenceError::DatabaseFatal(Some(
                            "Saved sensitive policy envelope is invalid".into(),
                        ))
                    })
                })
                .collect()
        })
    }

    pub fn rotate_sensitive_content_policy(
        &mut self,
        rotation: SensitivePolicySecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (old_ciphertext, old_nonce, old_fingerprint) = rotation.expected.into_parts();
        let (new_ciphertext, new_nonce, new_fingerprint) = rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, no_models, {
            diesel::sql_query("UPDATE user_sensitive_content_policy SET ciphertext=$1,nonce=$2,key_fingerprint=$3 WHERE user_id=$4 AND policy_revision=$5 AND ciphertext=$6 AND nonce=$7 AND key_fingerprint=$8")
                .bind::<Binary,_>(new_ciphertext).bind::<Binary,_>(new_nonce).bind::<Text,_>(new_fingerprint)
                .bind::<BigInt,_>(rotation.user_id).bind::<BigInt,_>(rotation.policy_revision)
                .bind::<Binary,_>(old_ciphertext).bind::<Binary,_>(old_nonce).bind::<Text,_>(old_fingerprint)
                .execute(&mut **connection).map_err(PersistenceError::from)
        })
    }

    pub fn load_user_totp_secrets_after(
        &mut self,
        after_user_id: i64,
        limit: i64,
    ) -> Result<Vec<StoredUserTotpSecret>, PersistenceError> {
        if after_user_id < 0 || !(1..=64).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(None));
        }
        startup_secret_execute!(self, connection, no_models, {
            let rows = diesel::sql_query("SELECT t.user_id,t.secret_ciphertext,t.secret_nonce,t.secret_key_fingerprint,t.last_accepted_step,t.enabled_at FROM user_totp t JOIN users u ON u.id=t.user_id WHERE t.user_id>$1 AND u.role IN ('admin','manager','user') ORDER BY t.user_id LIMIT $2")
                .bind::<BigInt, _>(after_user_id)
                .bind::<BigInt, _>(limit)
                .load::<UserTotpSecretRow>(&mut **connection)
                .map_err(PersistenceError::from)?;
            Ok(rows
                .into_iter()
                .map(|row| StoredUserTotpSecret {
                    user_id: row.user_id,
                    secret: StoredSecretEnvelopeState::classify(
                        row.secret_ciphertext,
                        row.secret_nonce,
                        row.secret_key_fingerprint.clone(),
                    ),
                    key_fingerprint_hint: row.secret_key_fingerprint,
                    last_accepted_step: row.last_accepted_step,
                    enabled_at: row.enabled_at,
                })
                .collect())
        })
    }

    pub fn rotate_user_totp_secret(
        &mut self,
        rotation: UserTotpSecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (old_ciphertext, old_nonce, old_fingerprint) = rotation.expected.into_parts();
        let (new_ciphertext, new_nonce, new_fingerprint) = rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, no_models, {
            diesel::sql_query("UPDATE user_totp SET secret_ciphertext=$1,secret_nonce=$2,secret_key_fingerprint=$3 WHERE user_id=$4 AND secret_ciphertext=$5 AND secret_nonce=$6 AND secret_key_fingerprint=$7 AND last_accepted_step=$8 AND enabled_at=$9")
                .bind::<Binary,_>(new_ciphertext).bind::<Binary,_>(new_nonce).bind::<Text,_>(new_fingerprint)
                .bind::<BigInt,_>(rotation.user_id).bind::<Binary,_>(old_ciphertext).bind::<Binary,_>(old_nonce).bind::<Text,_>(old_fingerprint)
                .bind::<BigInt,_>(rotation.expected_last_accepted_step).bind::<BigInt,_>(rotation.expected_enabled_at)
                .execute(&mut **connection).map_err(PersistenceError::from)
        })
    }

    pub fn load_downstream_secrets(
        &mut self,
    ) -> Result<Vec<StoredDownstreamSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            let rows = api_key_credential::table
                .filter(api_key_credential::dsl::revoked_at.is_null())
                .filter(api_key_credential::dsl::secret_ciphertext.is_not_null())
                .order(api_key_credential::dsl::api_key_id.asc())
                .select((
                    api_key_credential::dsl::api_key_id,
                    api_key_credential::dsl::secret_ciphertext,
                    api_key_credential::dsl::secret_nonce,
                    api_key_credential::dsl::secret_key_fingerprint,
                ))
                .load::<RawDownstreamSecret>(&mut **connection)
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to scan downstream api key secrets: {error}"
                    )))
                })?;
            Ok(rows
                .into_iter()
                .map(
                    |(id, ciphertext, nonce, key_fingerprint)| StoredDownstreamSecret {
                        id,
                        secret: StoredSecretEnvelopeState::classify(
                            ciphertext,
                            nonce,
                            key_fingerprint,
                        ),
                    },
                )
                .collect())
        })
    }

    pub fn rotate_downstream_secret(
        &mut self,
        rotation: DownstreamSecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (expected_ciphertext, expected_nonce, expected_fingerprint) =
            rotation.expected.into_parts();
        let (replacement_ciphertext, replacement_nonce, replacement_fingerprint) =
            rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, {
            diesel::update(
                api_key_credential::table.filter(
                    api_key_credential::dsl::api_key_id
                        .eq(rotation.id)
                        .and(api_key_credential::dsl::revoked_at.is_null())
                        .and(
                            api_key_credential::dsl::secret_ciphertext
                                .eq(Some(expected_ciphertext)),
                        )
                        .and(api_key_credential::dsl::secret_nonce.eq(Some(expected_nonce)))
                        .and(
                            api_key_credential::dsl::secret_key_fingerprint
                                .eq(Some(expected_fingerprint)),
                        ),
                ),
            )
            .set((
                api_key_credential::dsl::secret_ciphertext.eq(Some(replacement_ciphertext)),
                api_key_credential::dsl::secret_nonce.eq(Some(replacement_nonce)),
                api_key_credential::dsl::secret_key_fingerprint.eq(Some(replacement_fingerprint)),
            ))
            .execute(&mut **connection)
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to rotate downstream api key secret {}: {error}",
                    rotation.id
                )))
            })
        })
    }

    pub fn load_provider_secrets(&mut self) -> Result<Vec<StoredProviderSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            let rows = provider_credential::table
                .filter(provider_credential::dsl::deleted_at.is_null())
                .order(provider_credential::dsl::id.asc())
                .select((
                    provider_credential::dsl::id.assume_not_null(),
                    provider_credential::dsl::provider_id,
                    diesel::dsl::sql::<BigInt>("provider_credential.revision"),
                    provider_credential::dsl::secret_ciphertext,
                    provider_credential::dsl::secret_nonce,
                    provider_credential::dsl::secret_key_fingerprint,
                    provider_credential::dsl::secret_hmac,
                ))
                .load::<RawProviderSecret>(&mut **connection)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "Failed to scan provider API key secrets".to_string(),
                    ))
                })?;
            Ok(rows
                .into_iter()
                .map(
                    |(id, provider_id, revision, ciphertext, nonce, key_fingerprint, hmac)| {
                        StoredProviderSecret {
                            id,
                            provider_id,
                            revision,
                            secret: StoredProviderSecretEnvelopeState::classify(
                                ciphertext,
                                nonce,
                                key_fingerprint,
                                hmac,
                            ),
                        }
                    },
                )
                .collect())
        })
    }

    pub fn rotate_provider_secret(
        &mut self,
        rotation: ProviderSecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (expected_secret, expected_hmac) = rotation.expected.into_parts();
        let (expected_ciphertext, expected_nonce, expected_fingerprint) =
            expected_secret.into_parts();
        let (replacement_secret, replacement_hmac) = rotation.replacement.into_parts();
        let (replacement_ciphertext, replacement_nonce, replacement_fingerprint) =
            replacement_secret.into_parts();
        startup_secret_execute!(self, connection, {
            diesel::update(
                provider_credential::table.filter(
                    provider_credential::dsl::id
                        .eq(rotation.id)
                        .and(provider_credential::dsl::provider_id.eq(rotation.provider_id))
                        .and(
                            diesel::dsl::sql::<BigInt>("provider_credential.revision")
                                .eq(rotation.expected_revision),
                        )
                        .and(provider_credential::dsl::deleted_at.is_null())
                        .and(
                            provider_credential::dsl::secret_ciphertext
                                .eq(Some(expected_ciphertext)),
                        )
                        .and(provider_credential::dsl::secret_nonce.eq(Some(expected_nonce)))
                        .and(
                            provider_credential::dsl::secret_key_fingerprint
                                .eq(Some(expected_fingerprint)),
                        )
                        .and(provider_credential::dsl::secret_hmac.eq(Some(expected_hmac))),
                ),
            )
            .set((
                provider_credential::dsl::secret_ciphertext.eq(Some(replacement_ciphertext)),
                provider_credential::dsl::secret_nonce.eq(Some(replacement_nonce)),
                provider_credential::dsl::secret_key_fingerprint.eq(Some(replacement_fingerprint)),
                provider_credential::dsl::secret_hmac.eq(Some(replacement_hmac)),
            ))
            .execute(&mut **connection)
            .map_err(|_| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to rotate provider API key secret {}",
                    rotation.id
                )))
            })
        })
    }
}
