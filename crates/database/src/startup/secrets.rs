use crate::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    StoredSecretEnvelopeState,
};
use diesel::{
    Connection, PgConnection, QueryableByName, SqliteConnection,
    sql_types::{BigInt, Binary, Integer, Nullable, Text},
};

use crate::error::PersistenceError;

use super::{StartupDatabaseBackend, StartupDatabaseConnection};

type RawDownstreamSecret = (
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
);

type RawProviderSecret = (
    i64,
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
);

type RawManagerTotpSecret = (
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<i64>,
    Option<i64>,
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

pub struct StoredManagerTotpSecret {
    pub expected_epoch: String,
    pub secret: StoredSecretEnvelopeState,
    pub format_version_hint: Option<i32>,
    pub key_fingerprint_hint: Option<String>,
    pub last_accepted_step: Option<i64>,
    pub enabled_at: Option<i64>,
}

pub struct StoredUserTotpSecret {
    pub user_id: i64,
    pub binding_version: String,
    pub secret: StoredSecretEnvelopeState,
    pub format_version_hint: Option<i32>,
    pub key_fingerprint_hint: Option<String>,
    pub last_accepted_step: i64,
    pub enabled_at: i64,
}

#[derive(QueryableByName)]
struct UserTotpSecretRow {
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_ciphertext: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Binary>)]
    secret_nonce: Option<Vec<u8>>,
    #[diesel(sql_type = Nullable<Integer>)]
    secret_format_version: Option<i32>,
    #[diesel(sql_type = Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
    #[diesel(sql_type = BigInt)]
    last_accepted_step: i64,
    #[diesel(sql_type = BigInt)]
    enabled_at: i64,
    #[diesel(sql_type = Text)]
    binding_version: String,
}

#[derive(QueryableByName)]
struct NotificationSettingsSecretRow {
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Text)]
    secrets_payload: String,
}

#[derive(Clone)]
pub struct StoredNotificationSecrets {
    pub revision: cyder_domain::operations::SettingsRevision,
    pub secrets: crate::operations::NotificationSecrets,
    raw_payload: String,
}
impl std::fmt::Debug for StoredNotificationSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredNotificationSecrets")
            .field("revision", &self.revision)
            .field("secrets", &"[REDACTED]")
            .finish()
    }
}

#[cfg(any(test, feature = "test-support"))]
#[derive(QueryableByName)]
struct MigrationCountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

pub struct DownstreamSecretRotation {
    pub id: i64,
    pub expected: StoredSecretEnvelope,
    pub replacement: StoredSecretEnvelope,
}

pub struct ManagerTotpSecretRotation {
    pub expected_epoch: String,
    pub expected: StoredSecretEnvelope,
    pub expected_last_accepted_step: i64,
    pub expected_enabled_at: i64,
    pub replacement: StoredSecretEnvelope,
}

pub struct UserTotpSecretRotation {
    pub user_id: i64,
    pub expected_binding_version: String,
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
    pub payload_format_version: i32,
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
    #[cfg(any(test, feature = "test-support"))]
    pub fn operations_notifications_schema_present(&mut self) -> Result<bool, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let count=diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations WHERE version='20261004090000'").get_result::<MigrationCountRow>(&mut **connection).map_err(PersistenceError::from)?.value;
            Ok(count == 1)
        })
    }
    pub fn load_notification_secrets(
        &mut self,
    ) -> Result<StoredNotificationSecrets, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let row = diesel::sql_query(
                "SELECT revision,secrets_payload FROM operations_notification_settings WHERE id=1",
            )
            .get_result::<NotificationSettingsSecretRow>(&mut **connection)
            .map_err(PersistenceError::from)?;
            Ok(StoredNotificationSecrets {
                revision: cyder_domain::operations::SettingsRevision::new(row.revision).map_err(
                    |_| {
                        PersistenceError::DatabaseFatal(Some(
                            "notification revision is invalid".into(),
                        ))
                    },
                )?,
                secrets: crate::operations::NotificationSecrets::decode(&row.secrets_payload)
                    .map_err(|_| {
                        PersistenceError::DatabaseFatal(Some(
                            "notification envelope is invalid".into(),
                        ))
                    })?,
                raw_payload: row.secrets_payload,
            })
        })
    }
    /// Rotation changes ciphertext only. It preserves settings revision, audit
    /// facts and outbox destination identity; every field shares this startup TX.
    pub fn rotate_notification_secrets(
        &mut self,
        expected: &StoredNotificationSecrets,
        replacement: &crate::operations::NotificationSecrets,
    ) -> Result<usize, PersistenceError> {
        let old = expected.raw_payload.clone();
        let new = replacement.encode().map_err(|_| {
            PersistenceError::DatabaseFatal(Some("notification envelope is invalid".into()))
        })?;
        startup_secret_execute!(self, connection, no_models, {
            diesel::sql_query("UPDATE operations_notification_settings SET secrets_payload=$1 WHERE id=1 AND revision=$2 AND secrets_payload=$3").bind::<Text,_>(new).bind::<BigInt,_>(expected.revision.get()).bind::<Text,_>(old).execute(&mut **connection).map_err(PersistenceError::from)
        })
    }
    #[cfg(feature = "test-support")]
    pub fn sensitive_content_schema_present(&mut self) -> Result<bool, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let count = diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations WHERE version='20260930120000'")
                .get_result::<MigrationCountRow>(&mut **connection).map_err(PersistenceError::from)?.value;
            Ok(count == 1)
        })
    }

    /// Rotation works on a small ordered batch rather than retaining every
    /// policy envelope until the last User has been checked.
    pub fn load_sensitive_content_policies_after(
        &mut self,
        last_user_id: i64,
    ) -> Result<Vec<crate::sensitive_content::StoredSensitivePolicy>, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let rows = diesel::sql_query("SELECT user_id,policy_revision,payload_format_version,ciphertext,nonce,secret_format_version,key_fingerprint,created_at,updated_at FROM user_sensitive_content_policy WHERE user_id>$1 ORDER BY user_id LIMIT 16")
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
    /// Includes every saved policy, even when all of its rules are disabled.
    pub fn load_sensitive_content_policies(
        &mut self,
    ) -> Result<Vec<crate::sensitive_content::StoredSensitivePolicy>, PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let rows = diesel::sql_query("SELECT user_id,policy_revision,payload_format_version,ciphertext,nonce,secret_format_version,key_fingerprint,created_at,updated_at FROM user_sensitive_content_policy ORDER BY user_id")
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
        // Logical revision, payload version, and timestamps never change here.
        let (old_ciphertext, old_nonce, old_format, old_fingerprint) =
            rotation.expected.into_parts();
        let (new_ciphertext, new_nonce, new_format, new_fingerprint) =
            rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, no_models, {
            diesel::sql_query("UPDATE user_sensitive_content_policy SET ciphertext=$1,nonce=$2,secret_format_version=$3,key_fingerprint=$4 WHERE user_id=$5 AND policy_revision=$6 AND payload_format_version=$7 AND ciphertext=$8 AND nonce=$9 AND secret_format_version=$10 AND key_fingerprint=$11")
                .bind::<Binary,_>(new_ciphertext).bind::<Binary,_>(new_nonce).bind::<Integer,_>(new_format).bind::<Text,_>(new_fingerprint)
                .bind::<BigInt,_>(rotation.user_id).bind::<BigInt,_>(rotation.policy_revision).bind::<Integer,_>(rotation.payload_format_version)
                .bind::<Binary,_>(old_ciphertext).bind::<Binary,_>(old_nonce).bind::<Integer,_>(old_format).bind::<Text,_>(old_fingerprint)
                .execute(&mut **connection).map_err(PersistenceError::from)
        })
    }
    #[cfg(feature = "test-support")]
    pub fn user_login_schema_present(&mut self) -> Result<bool, PersistenceError> {
        startup_secret_execute!(self, connection, {
            let count = diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations WHERE version='20260928120000'")
                .get_result::<MigrationCountRow>(&mut **connection)
                .map_err(PersistenceError::from)?
                .value;
            Ok(count == 1)
        })
    }

    /// The single-admin read remains available for historical status fixtures.
    #[cfg(any(test, feature = "test-support"))]
    pub fn load_user_totp_secret(
        &mut self,
    ) -> Result<Option<StoredUserTotpSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            let row = diesel::sql_query("SELECT t.user_id,t.secret_ciphertext,t.secret_nonce,t.secret_format_version,t.secret_key_fingerprint,t.last_accepted_step,t.enabled_at,t.binding_version FROM user_totp t JOIN users u ON u.id=t.user_id WHERE u.role='admin' ORDER BY t.user_id LIMIT 1")
                .get_result::<UserTotpSecretRow>(&mut **connection)
                .optional().map_err(PersistenceError::from)?;
            Ok(row.map(|row| StoredUserTotpSecret {
                user_id: row.user_id,
                binding_version: row.binding_version,
                secret: StoredSecretEnvelopeState::classify(
                    row.secret_ciphertext,
                    row.secret_nonce,
                    row.secret_format_version,
                    row.secret_key_fingerprint.clone(),
                ),
                format_version_hint: row.secret_format_version,
                key_fingerprint_hint: row.secret_key_fingerprint,
                last_accepted_step: row.last_accepted_step,
                enabled_at: row.enabled_at,
            }))
        })
    }

    /// Startup must inspect every retained identity, including disabled accounts
    /// that can be enabled later. Keep each page bounded and order by immutable ID.
    pub fn load_user_totp_secrets_after(
        &mut self,
        after_user_id: i64,
        limit: i64,
    ) -> Result<Vec<StoredUserTotpSecret>, PersistenceError> {
        if after_user_id < 0 || !(1..=64).contains(&limit) {
            return Err(PersistenceError::ParamInvalid(None));
        }
        startup_secret_execute!(self, connection, {
            let rows = diesel::sql_query("SELECT t.user_id,t.secret_ciphertext,t.secret_nonce,t.secret_format_version,t.secret_key_fingerprint,t.last_accepted_step,t.enabled_at,t.binding_version FROM user_totp t JOIN users u ON u.id=t.user_id WHERE t.user_id>$1 AND u.role IN ('admin','manager','user') ORDER BY t.user_id LIMIT $2")
                .bind::<BigInt, _>(after_user_id)
                .bind::<BigInt, _>(limit)
                .load::<UserTotpSecretRow>(&mut **connection)
                .map_err(PersistenceError::from)?;
            Ok(rows
                .into_iter()
                .map(|row| StoredUserTotpSecret {
                    user_id: row.user_id,
                    binding_version: row.binding_version,
                    secret: StoredSecretEnvelopeState::classify(
                        row.secret_ciphertext,
                        row.secret_nonce,
                        row.secret_format_version,
                        row.secret_key_fingerprint.clone(),
                    ),
                    format_version_hint: row.secret_format_version,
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
        let (old_ciphertext, old_nonce, old_format, old_fingerprint) =
            rotation.expected.into_parts();
        let (new_ciphertext, new_nonce, new_format, new_fingerprint) =
            rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, {
            diesel::sql_query("UPDATE user_totp SET secret_ciphertext=$1,secret_nonce=$2,secret_format_version=$3,secret_key_fingerprint=$4,binding_version='USER_V1' WHERE user_id=$5 AND binding_version=$6 AND secret_ciphertext=$7 AND secret_nonce=$8 AND secret_format_version=$9 AND secret_key_fingerprint=$10 AND last_accepted_step=$11 AND enabled_at=$12")
                .bind::<Binary,_>(new_ciphertext).bind::<Binary,_>(new_nonce)
                .bind::<Integer,_>(new_format).bind::<Text,_>(new_fingerprint)
                .bind::<BigInt,_>(rotation.user_id).bind::<Text,_>(rotation.expected_binding_version)
                .bind::<Binary,_>(old_ciphertext).bind::<Binary,_>(old_nonce)
                .bind::<Integer,_>(old_format).bind::<Text,_>(old_fingerprint)
                .bind::<BigInt,_>(rotation.expected_last_accepted_step)
                .bind::<BigInt,_>(rotation.expected_enabled_at)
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
                    api_key_credential::dsl::secret_format_version,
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
                .map(|(id, ciphertext, nonce, format_version, key_fingerprint)| {
                    StoredDownstreamSecret {
                        id,
                        secret: StoredSecretEnvelopeState::classify(
                            ciphertext,
                            nonce,
                            format_version,
                            key_fingerprint,
                        ),
                    }
                })
                .collect())
        })
    }

    pub fn rotate_downstream_secret(
        &mut self,
        rotation: DownstreamSecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (expected_ciphertext, expected_nonce, expected_format_version, expected_fingerprint) =
            rotation.expected.into_parts();
        let (
            replacement_ciphertext,
            replacement_nonce,
            replacement_format_version,
            replacement_fingerprint,
        ) = rotation.replacement.into_parts();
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
                            api_key_credential::dsl::secret_format_version
                                .eq(Some(expected_format_version)),
                        )
                        .and(
                            api_key_credential::dsl::secret_key_fingerprint
                                .eq(Some(expected_fingerprint)),
                        ),
                ),
            )
            .set((
                api_key_credential::dsl::secret_ciphertext.eq(Some(replacement_ciphertext)),
                api_key_credential::dsl::secret_nonce.eq(Some(replacement_nonce)),
                api_key_credential::dsl::secret_format_version.eq(Some(replacement_format_version)),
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

    #[cfg(feature = "test-support")]
    pub fn load_manager_totp_secret(
        &mut self,
    ) -> Result<Option<StoredManagerTotpSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            let row = manager_credential::table
                .filter(manager_credential::dsl::singleton_id.eq(1_i16))
                .select((
                    manager_credential::dsl::credential_epoch,
                    manager_credential::dsl::totp_secret_ciphertext,
                    manager_credential::dsl::totp_secret_nonce,
                    manager_credential::dsl::totp_secret_format_version,
                    manager_credential::dsl::totp_secret_key_fingerprint,
                    manager_credential::dsl::totp_last_accepted_step,
                    manager_credential::dsl::totp_enabled_at,
                ))
                .first::<RawManagerTotpSecret>(&mut **connection)
                .optional()
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to scan manager TOTP secret: {error}"
                    )))
                })?;
            Ok(row.map(
                |(
                    expected_epoch,
                    ciphertext,
                    nonce,
                    format_version,
                    key_fingerprint,
                    last_accepted_step,
                    enabled_at,
                )| StoredManagerTotpSecret {
                    expected_epoch,
                    secret: StoredSecretEnvelopeState::classify(
                        ciphertext,
                        nonce,
                        format_version,
                        key_fingerprint.clone(),
                    ),
                    format_version_hint: format_version,
                    key_fingerprint_hint: key_fingerprint,
                    last_accepted_step,
                    enabled_at,
                },
            ))
        })
    }

    #[cfg(feature = "test-support")]
    pub fn rotate_manager_totp_secret(
        &mut self,
        rotation: ManagerTotpSecretRotation,
    ) -> Result<usize, PersistenceError> {
        let (expected_ciphertext, expected_nonce, expected_format_version, expected_fingerprint) =
            rotation.expected.into_parts();
        let (
            replacement_ciphertext,
            replacement_nonce,
            replacement_format_version,
            replacement_fingerprint,
        ) = rotation.replacement.into_parts();
        startup_secret_execute!(self, connection, {
            diesel::update(
                manager_credential::table.filter(
                    manager_credential::dsl::singleton_id
                        .eq(1_i16)
                        .and(manager_credential::dsl::credential_epoch.eq(rotation.expected_epoch))
                        .and(
                            manager_credential::dsl::totp_secret_ciphertext
                                .eq(Some(expected_ciphertext)),
                        )
                        .and(manager_credential::dsl::totp_secret_nonce.eq(Some(expected_nonce)))
                        .and(
                            manager_credential::dsl::totp_secret_format_version
                                .eq(Some(expected_format_version)),
                        )
                        .and(
                            manager_credential::dsl::totp_secret_key_fingerprint
                                .eq(Some(expected_fingerprint)),
                        )
                        .and(
                            manager_credential::dsl::totp_last_accepted_step
                                .eq(Some(rotation.expected_last_accepted_step)),
                        )
                        .and(
                            manager_credential::dsl::totp_enabled_at
                                .eq(Some(rotation.expected_enabled_at)),
                        ),
                ),
            )
            .set((
                manager_credential::dsl::totp_secret_ciphertext.eq(Some(replacement_ciphertext)),
                manager_credential::dsl::totp_secret_nonce.eq(Some(replacement_nonce)),
                manager_credential::dsl::totp_secret_format_version
                    .eq(Some(replacement_format_version)),
                manager_credential::dsl::totp_secret_key_fingerprint
                    .eq(Some(replacement_fingerprint)),
            ))
            .execute(&mut **connection)
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to rotate manager TOTP secret: {error}"
                )))
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn verify_empty_provider_secret_fixture(&mut self) -> Result<(), PersistenceError> {
        startup_secret_execute!(self, connection, no_models, {
            let count = diesel::sql_query(
                "SELECT COUNT(*) AS value FROM provider_credential WHERE deleted_at IS NULL",
            )
            .get_result::<MigrationCountRow>(&mut **connection)
            .map_err(PersistenceError::from)?
            .value;
            if count != 0 {
                return Err(PersistenceError::ParamInvalid(Some(
                    "historical empty Provider fixture contains live credentials".into(),
                )));
            }
            Ok(())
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
                    provider_credential::dsl::secret_format_version,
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
                    |(
                        id,
                        provider_id,
                        revision,
                        ciphertext,
                        nonce,
                        format_version,
                        key_fingerprint,
                        hmac,
                    )| StoredProviderSecret {
                        id,
                        provider_id,
                        revision,
                        secret: StoredProviderSecretEnvelopeState::classify(
                            ciphertext,
                            nonce,
                            format_version.and_then(|value| i32::try_from(value).ok()),
                            key_fingerprint,
                            hmac,
                        ),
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
        let (expected_ciphertext, expected_nonce, expected_format_version, expected_fingerprint) =
            expected_secret.into_parts();
        let (replacement_secret, replacement_hmac) = rotation.replacement.into_parts();
        let (
            replacement_ciphertext,
            replacement_nonce,
            replacement_format_version,
            replacement_fingerprint,
        ) = replacement_secret.into_parts();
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
                            provider_credential::dsl::secret_format_version
                                .eq(Some(expected_format_version)),
                        )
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
                provider_credential::dsl::secret_format_version
                    .eq(Some(replacement_format_version)),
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
