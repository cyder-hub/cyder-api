use diesel::{Connection, PgConnection, SqliteConnection};

use crate::database::error::PersistenceError;

use super::{StartupDatabaseBackend, StartupDatabaseConnection};

pub(crate) type StoredDownstreamSecret = (
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
);

pub(crate) type StoredProviderSecret = (
    i64,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
);

pub(crate) type StoredManagerTotpSecret = (
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<i64>,
    Option<i64>,
);

pub(crate) struct DownstreamSecretRotation {
    pub id: i64,
    pub expected_ciphertext: Vec<u8>,
    pub expected_nonce: Vec<u8>,
    pub expected_format_version: i32,
    pub expected_fingerprint: String,
    pub replacement_ciphertext: Vec<u8>,
    pub replacement_nonce: Vec<u8>,
    pub replacement_format_version: i32,
    pub replacement_fingerprint: String,
}

pub(crate) struct ManagerTotpSecretRotation {
    pub expected_epoch: String,
    pub expected_ciphertext: Vec<u8>,
    pub expected_nonce: Vec<u8>,
    pub expected_format_version: i32,
    pub expected_fingerprint: String,
    pub expected_last_accepted_step: i64,
    pub expected_enabled_at: i64,
    pub replacement_ciphertext: Vec<u8>,
    pub replacement_nonce: Vec<u8>,
    pub replacement_format_version: i32,
    pub replacement_fingerprint: String,
}

pub(crate) struct ProviderSecretRotation {
    pub id: i64,
    pub provider_id: i64,
    pub expected_ciphertext: Vec<u8>,
    pub expected_nonce: Vec<u8>,
    pub expected_format_version: i32,
    pub expected_fingerprint: String,
    pub expected_hmac: String,
    pub replacement_ciphertext: Vec<u8>,
    pub replacement_nonce: Vec<u8>,
    pub replacement_format_version: i32,
    pub replacement_fingerprint: String,
    pub replacement_hmac: String,
}

pub(crate) enum StartupSecretTransaction<'a> {
    Postgres(&'a mut PgConnection),
    Sqlite(&'a mut SqliteConnection),
}

#[derive(Debug)]
pub(crate) enum StartupSecretTransactionError<E> {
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
    ($transaction:expr, $conn:ident, $block:block) => {{
        match $transaction {
            StartupSecretTransaction::Postgres($conn) => {
                use crate::database::_postgres_schema::*;
                use diesel::prelude::*;
                $block
            }
            StartupSecretTransaction::Sqlite($conn) => {
                use crate::database::_sqlite_schema::*;
                use diesel::prelude::*;
                $block
            }
        }
    }};
}

pub(crate) fn with_startup_secret_transaction<T, E>(
    connection: &mut StartupDatabaseConnection,
    operation: impl FnOnce(
        &mut StartupSecretTransaction<'_>,
    ) -> Result<T, StartupSecretTransactionError<E>>,
) -> Result<T, StartupSecretTransactionError<E>> {
    let mut operation = Some(operation);
    match connection.backend_mut() {
        StartupDatabaseBackend::Postgres(connection) => connection.transaction(|connection| {
            let mut transaction = StartupSecretTransaction::Postgres(connection);
            operation
                .take()
                .expect("startup secret transaction operation should run once")(
                &mut transaction
            )
        }),
        StartupDatabaseBackend::Sqlite(connection) => connection.transaction(|connection| {
            let mut transaction = StartupSecretTransaction::Sqlite(connection);
            operation
                .take()
                .expect("startup secret transaction operation should run once")(
                &mut transaction
            )
        }),
    }
}

impl StartupSecretTransaction<'_> {
    pub(crate) fn load_downstream_secrets(
        &mut self,
    ) -> Result<Vec<StoredDownstreamSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            api_key::table
                .filter(api_key::dsl::secret_ciphertext.is_not_null())
                .order(api_key::dsl::id.asc())
                .select((
                    api_key::dsl::id,
                    api_key::dsl::secret_ciphertext,
                    api_key::dsl::secret_nonce,
                    api_key::dsl::secret_format_version,
                    api_key::dsl::secret_key_fingerprint,
                ))
                .load::<StoredDownstreamSecret>(&mut **connection)
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to scan downstream api key secrets: {error}"
                    )))
                })
        })
    }

    pub(crate) fn rotate_downstream_secret(
        &mut self,
        rotation: DownstreamSecretRotation,
    ) -> Result<usize, PersistenceError> {
        startup_secret_execute!(self, connection, {
            diesel::update(
                api_key::table.filter(
                    api_key::dsl::id
                        .eq(rotation.id)
                        .and(api_key::dsl::secret_ciphertext.eq(Some(rotation.expected_ciphertext)))
                        .and(api_key::dsl::secret_nonce.eq(Some(rotation.expected_nonce)))
                        .and(
                            api_key::dsl::secret_format_version
                                .eq(Some(rotation.expected_format_version)),
                        )
                        .and(
                            api_key::dsl::secret_key_fingerprint
                                .eq(Some(rotation.expected_fingerprint)),
                        ),
                ),
            )
            .set((
                api_key::dsl::secret_ciphertext.eq(Some(rotation.replacement_ciphertext)),
                api_key::dsl::secret_nonce.eq(Some(rotation.replacement_nonce)),
                api_key::dsl::secret_format_version.eq(Some(rotation.replacement_format_version)),
                api_key::dsl::secret_key_fingerprint.eq(Some(rotation.replacement_fingerprint)),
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

    pub(crate) fn load_manager_totp_secret(
        &mut self,
    ) -> Result<Option<StoredManagerTotpSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            manager_credential::table
                .filter(manager_credential::dsl::manager_id.eq(0_i64))
                .select((
                    manager_credential::dsl::credential_epoch,
                    manager_credential::dsl::totp_secret_ciphertext,
                    manager_credential::dsl::totp_secret_nonce,
                    manager_credential::dsl::totp_secret_format_version,
                    manager_credential::dsl::totp_secret_key_fingerprint,
                    manager_credential::dsl::totp_last_accepted_step,
                    manager_credential::dsl::totp_enabled_at,
                ))
                .first::<StoredManagerTotpSecret>(&mut **connection)
                .optional()
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "Failed to scan manager TOTP secret: {error}"
                    )))
                })
        })
    }

    pub(crate) fn rotate_manager_totp_secret(
        &mut self,
        rotation: ManagerTotpSecretRotation,
    ) -> Result<usize, PersistenceError> {
        startup_secret_execute!(self, connection, {
            diesel::update(
                manager_credential::table.filter(
                    manager_credential::dsl::manager_id
                        .eq(0_i64)
                        .and(manager_credential::dsl::credential_epoch.eq(rotation.expected_epoch))
                        .and(
                            manager_credential::dsl::totp_secret_ciphertext
                                .eq(Some(rotation.expected_ciphertext)),
                        )
                        .and(
                            manager_credential::dsl::totp_secret_nonce
                                .eq(Some(rotation.expected_nonce)),
                        )
                        .and(
                            manager_credential::dsl::totp_secret_format_version
                                .eq(Some(rotation.expected_format_version)),
                        )
                        .and(
                            manager_credential::dsl::totp_secret_key_fingerprint
                                .eq(Some(rotation.expected_fingerprint)),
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
                manager_credential::dsl::totp_secret_ciphertext
                    .eq(Some(rotation.replacement_ciphertext)),
                manager_credential::dsl::totp_secret_nonce.eq(Some(rotation.replacement_nonce)),
                manager_credential::dsl::totp_secret_format_version
                    .eq(Some(rotation.replacement_format_version)),
                manager_credential::dsl::totp_secret_key_fingerprint
                    .eq(Some(rotation.replacement_fingerprint)),
            ))
            .execute(&mut **connection)
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "Failed to rotate manager TOTP secret: {error}"
                )))
            })
        })
    }

    pub(crate) fn load_provider_secrets(
        &mut self,
    ) -> Result<Vec<StoredProviderSecret>, PersistenceError> {
        startup_secret_execute!(self, connection, {
            provider_api_key::table
                .filter(provider_api_key::dsl::deleted_at.is_null())
                .order(provider_api_key::dsl::id.asc())
                .select((
                    provider_api_key::dsl::id,
                    provider_api_key::dsl::provider_id,
                    provider_api_key::dsl::secret_ciphertext,
                    provider_api_key::dsl::secret_nonce,
                    provider_api_key::dsl::secret_format_version,
                    provider_api_key::dsl::secret_key_fingerprint,
                    provider_api_key::dsl::secret_hmac,
                ))
                .load::<StoredProviderSecret>(&mut **connection)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "Failed to scan provider API key secrets".to_string(),
                    ))
                })
        })
    }

    pub(crate) fn rotate_provider_secret(
        &mut self,
        rotation: ProviderSecretRotation,
    ) -> Result<usize, PersistenceError> {
        startup_secret_execute!(self, connection, {
            diesel::update(
                provider_api_key::table.filter(
                    provider_api_key::dsl::id
                        .eq(rotation.id)
                        .and(provider_api_key::dsl::provider_id.eq(rotation.provider_id))
                        .and(provider_api_key::dsl::deleted_at.is_null())
                        .and(
                            provider_api_key::dsl::secret_ciphertext
                                .eq(Some(rotation.expected_ciphertext)),
                        )
                        .and(provider_api_key::dsl::secret_nonce.eq(Some(rotation.expected_nonce)))
                        .and(
                            provider_api_key::dsl::secret_format_version
                                .eq(Some(rotation.expected_format_version)),
                        )
                        .and(
                            provider_api_key::dsl::secret_key_fingerprint
                                .eq(Some(rotation.expected_fingerprint)),
                        )
                        .and(provider_api_key::dsl::secret_hmac.eq(Some(rotation.expected_hmac))),
                ),
            )
            .set((
                provider_api_key::dsl::secret_ciphertext.eq(Some(rotation.replacement_ciphertext)),
                provider_api_key::dsl::secret_nonce.eq(Some(rotation.replacement_nonce)),
                provider_api_key::dsl::secret_format_version
                    .eq(Some(rotation.replacement_format_version)),
                provider_api_key::dsl::secret_key_fingerprint
                    .eq(Some(rotation.replacement_fingerprint)),
                provider_api_key::dsl::secret_hmac.eq(Some(rotation.replacement_hmac)),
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
