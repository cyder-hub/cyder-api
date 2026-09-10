use std::fmt;

use diesel::prelude::*;

use super::instance::{
    ManagerAuthInstance, NewManagerAuthInstance, NewStoredManagerAuthInstance,
    StoredManagerAuthInstance,
};
use super::recovery::NewManagerTotpRecoveryCode;
use crate::runtime::{
    DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
};
use cyder_domain::auth::{
    ExpectedManagerTotpState, MANAGER_CREDENTIAL_SINGLETON_ID, MANAGER_ID, MANAGER_SUBJECT,
    validate_manager_credential_epoch, validate_manager_credential_fields,
    validate_manager_recovery_code_record, validate_manager_totp_envelope,
};

#[derive(Clone, PartialEq, Eq)]
pub struct ManagerCredential {
    pub manager_id: i64,
    pub manager_subject: String,
    pub password_verifier: String,
    pub credential_epoch: String,
    pub totp_secret_ciphertext: Option<Vec<u8>>,
    pub totp_secret_nonce: Option<Vec<u8>>,
    pub totp_secret_format_version: Option<i32>,
    pub totp_secret_key_fingerprint: Option<String>,
    pub totp_last_accepted_step: Option<i64>,
    pub totp_enabled_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ManagerTotpSecret {
    pub secret_ciphertext: Vec<u8>,
    pub secret_nonce: Vec<u8>,
    pub secret_format_version: i32,
    pub secret_key_fingerprint: String,
    pub last_accepted_step: i64,
    pub enabled_at: i64,
}

#[derive(Clone)]
pub struct NewManagerCredential {
    pub password_verifier: String,
    pub credential_epoch: String,
    pub now: i64,
}

#[derive(Clone)]
pub struct RotatedManagerCredential {
    pub password_verifier: String,
    pub credential_epoch: String,
    pub now: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerCredentialRepositoryError {
    AlreadyInitialized,
    EpochConflict,
    StateConflict,
    TotpStepConflict,
    RecoveryCodeConflict,
    ContractViolation(String),
    Storage(String),
}

impl fmt::Display for ManagerCredentialRepositoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyInitialized => {
                formatter.write_str("manager credential already initialized")
            }
            Self::EpochConflict => formatter.write_str("manager credential epoch conflict"),
            Self::StateConflict => formatter.write_str("manager TOTP state conflict"),
            Self::TotpStepConflict => formatter.write_str("manager TOTP step conflict"),
            Self::RecoveryCodeConflict => {
                formatter.write_str("manager TOTP recovery code conflict")
            }
            Self::ContractViolation(context) => {
                write!(
                    formatter,
                    "manager credential mutation contract violation: {context}"
                )
            }
            Self::Storage(context) => {
                write!(formatter, "manager credential storage error: {context}")
            }
        }
    }
}

impl std::error::Error for ManagerCredentialRepositoryError {}

impl From<diesel::result::Error> for ManagerCredentialRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        storage_error("transaction failed", error)
    }
}

impl From<crate::error::PersistenceError> for ManagerCredentialRepositoryError {
    fn from(error: crate::error::PersistenceError) -> Self {
        manager_credential_storage_error("database runtime failed", error)
    }
}

pub struct ManagerCredentialSessionMutation {
    pub credential: ManagerCredential,
    pub session: ManagerAuthInstance,
    pub revoked_sessions: usize,
}

pub struct ManagerRecoveryStartMutation {
    pub revoked_sessions: usize,
}

mod _postgres_model {
    use super::*;
    use crate::_postgres_schema::manager_credential;

    #[derive(Queryable, Selectable, Identifiable)]
    #[diesel(table_name = manager_credential)]
    #[diesel(primary_key(singleton_id))]
    pub(super) struct ManagerCredentialDb {
        singleton_id: i16,
        password_verifier: String,
        credential_epoch: String,
        totp_secret_ciphertext: Option<Vec<u8>>,
        totp_secret_nonce: Option<Vec<u8>>,
        totp_secret_format_version: Option<i32>,
        totp_secret_key_fingerprint: Option<String>,
        totp_last_accepted_step: Option<i64>,
        totp_enabled_at: Option<i64>,
        created_at: i64,
        updated_at: i64,
    }

    #[derive(Insertable)]
    #[diesel(table_name = manager_credential)]
    pub(super) struct NewManagerCredentialDb {
        singleton_id: i16,
        password_verifier: String,
        credential_epoch: String,
        created_at: i64,
        updated_at: i64,
    }

    impl ManagerCredentialDb {
        pub(super) fn from_db(self) -> ManagerCredential {
            ManagerCredential {
                manager_id: MANAGER_ID,
                manager_subject: MANAGER_SUBJECT.to_string(),
                password_verifier: self.password_verifier,
                credential_epoch: self.credential_epoch,
                totp_secret_ciphertext: self.totp_secret_ciphertext,
                totp_secret_nonce: self.totp_secret_nonce,
                totp_secret_format_version: self.totp_secret_format_version,
                totp_secret_key_fingerprint: self.totp_secret_key_fingerprint,
                totp_last_accepted_step: self.totp_last_accepted_step,
                totp_enabled_at: self.totp_enabled_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            }
        }
    }

    impl NewManagerCredentialDb {
        pub(super) fn from_new(value: &NewManagerCredential) -> Self {
            Self {
                singleton_id: MANAGER_CREDENTIAL_SINGLETON_ID,
                password_verifier: value.password_verifier.clone(),
                credential_epoch: value.credential_epoch.clone(),
                created_at: value.now,
                updated_at: value.now,
            }
        }
    }
}

mod _sqlite_model {
    use super::*;
    use crate::_sqlite_schema::manager_credential;

    #[derive(Queryable, Selectable, Identifiable)]
    #[diesel(table_name = manager_credential)]
    #[diesel(primary_key(singleton_id))]
    pub(super) struct ManagerCredentialDb {
        singleton_id: i16,
        password_verifier: String,
        credential_epoch: String,
        totp_secret_ciphertext: Option<Vec<u8>>,
        totp_secret_nonce: Option<Vec<u8>>,
        totp_secret_format_version: Option<i32>,
        totp_secret_key_fingerprint: Option<String>,
        totp_last_accepted_step: Option<i64>,
        totp_enabled_at: Option<i64>,
        created_at: i64,
        updated_at: i64,
    }

    #[derive(Insertable)]
    #[diesel(table_name = manager_credential)]
    pub(super) struct NewManagerCredentialDb {
        singleton_id: i16,
        password_verifier: String,
        credential_epoch: String,
        created_at: i64,
        updated_at: i64,
    }

    impl ManagerCredentialDb {
        pub(super) fn from_db(self) -> ManagerCredential {
            ManagerCredential {
                manager_id: MANAGER_ID,
                manager_subject: MANAGER_SUBJECT.to_string(),
                password_verifier: self.password_verifier,
                credential_epoch: self.credential_epoch,
                totp_secret_ciphertext: self.totp_secret_ciphertext,
                totp_secret_nonce: self.totp_secret_nonce,
                totp_secret_format_version: self.totp_secret_format_version,
                totp_secret_key_fingerprint: self.totp_secret_key_fingerprint,
                totp_last_accepted_step: self.totp_last_accepted_step,
                totp_enabled_at: self.totp_enabled_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            }
        }
    }

    impl NewManagerCredentialDb {
        pub(super) fn from_new(value: &NewManagerCredential) -> Self {
            Self {
                singleton_id: MANAGER_CREDENTIAL_SINGLETON_ID,
                password_verifier: value.password_verifier.clone(),
                credential_epoch: value.credential_epoch.clone(),
                created_at: value.now,
                updated_at: value.now,
            }
        }
    }
}

pub(crate) fn manager_credential_storage_error(
    context: &str,
    error: impl fmt::Display,
) -> ManagerCredentialRepositoryError {
    ManagerCredentialRepositoryError::Storage(format!("{context}: {error}"))
}

fn storage_error(context: &str, error: impl fmt::Display) -> ManagerCredentialRepositoryError {
    manager_credential_storage_error(context, error)
}

fn map_insert_error(error: diesel::result::Error) -> ManagerCredentialRepositoryError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => ManagerCredentialRepositoryError::AlreadyInitialized,
        other => storage_error("insert failed", other),
    }
}

macro_rules! revoke_active_async {
    ($conn:expr, $now:expr, $reason:expr) => {{
        let query = diesel::update(
            manager_auth_instance::table.filter(manager_auth_instance::dsl::revoked_at.is_null()),
        )
        .set((
            manager_auth_instance::dsl::revoked_at.eq(Some($now)),
            manager_auth_instance::dsl::revoked_reason.eq(Some($reason.to_string())),
        ));
        let result: Result<usize, diesel::result::Error> =
            diesel_async::RunQueryDsl::execute(query, &mut *$conn).await;
        result.map_err(|error| storage_error("session revocation failed", error))
    }};
}

macro_rules! insert_session_async {
    ($conn:expr, $new_session:expr) => {{
        let row = NewStoredManagerAuthInstance::try_from_domain($new_session)
            .map_err(|error| ManagerCredentialRepositoryError::Storage(error.to_string()))?;
        let query = diesel::insert_into(manager_auth_instance::table)
            .values(NewStoredManagerAuthInstanceDb::to_db(&row))
            .returning(StoredManagerAuthInstanceDb::as_returning());
        diesel_async::RunQueryDsl::get_result::<StoredManagerAuthInstanceDb>(query, &mut *$conn)
            .await
            .map(StoredManagerAuthInstanceDb::from_db)
            .map(StoredManagerAuthInstance::into_domain)
            .map_err(|error| storage_error("session insert failed", error))
    }};
}

macro_rules! require_lifecycle_update_async {
    ($conn:expr, $expected_epoch:expr, $updated:expr) => {{
        if let Some(updated) = $updated {
            updated
        } else {
            let query = manager_credential::table
                .filter(manager_credential::dsl::singleton_id.eq(1_i16))
                .select(manager_credential::dsl::credential_epoch);
            let epoch = diesel_async::RunQueryDsl::first::<String>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| storage_error("TOTP lifecycle conflict lookup failed", error))?;
            return match epoch {
                Some(epoch) if epoch.as_str() != $expected_epoch.as_str() => {
                    Err(ManagerCredentialRepositoryError::EpochConflict)
                }
                _ => Err(ManagerCredentialRepositoryError::StateConflict),
            };
        }
    }};
}

macro_rules! install_totp_async_body {
    ($conn:expr, $expected_epoch:expr, $expected_state:expr, $new_epoch:expr, $totp:expr, $recovery_codes:expr, $new_session:expr, $now:expr, $revoke_reason:expr) => {{
        let target = manager_credential::table.filter(
            manager_credential::dsl::singleton_id
                .eq(1_i16)
                .and(manager_credential::dsl::credential_epoch.eq($expected_epoch)),
        );
        let updated = match $expected_state {
            ExpectedManagerTotpState::Disabled => {
                let query = diesel::update(
                    target.filter(manager_credential::dsl::totp_secret_ciphertext.is_null()),
                )
                .set((
                    manager_credential::dsl::credential_epoch.eq($new_epoch),
                    manager_credential::dsl::totp_secret_ciphertext
                        .eq(Some(&$totp.secret_ciphertext)),
                    manager_credential::dsl::totp_secret_nonce.eq(Some(&$totp.secret_nonce)),
                    manager_credential::dsl::totp_secret_format_version
                        .eq(Some($totp.secret_format_version)),
                    manager_credential::dsl::totp_secret_key_fingerprint
                        .eq(Some(&$totp.secret_key_fingerprint)),
                    manager_credential::dsl::totp_last_accepted_step
                        .eq(Some($totp.last_accepted_step)),
                    manager_credential::dsl::totp_enabled_at.eq(Some($totp.enabled_at)),
                    manager_credential::dsl::updated_at.eq($now),
                ))
                .returning(ManagerCredentialDb::as_returning());
                diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(query, &mut *$conn)
                    .await
                    .optional()
            }
            ExpectedManagerTotpState::Enabled => {
                let query = diesel::update(
                    target.filter(
                        manager_credential::dsl::totp_secret_ciphertext
                            .is_not_null()
                            .and(
                                manager_credential::dsl::totp_last_accepted_step
                                    .lt($totp.last_accepted_step),
                            ),
                    ),
                )
                .set((
                    manager_credential::dsl::credential_epoch.eq($new_epoch),
                    manager_credential::dsl::totp_secret_ciphertext
                        .eq(Some(&$totp.secret_ciphertext)),
                    manager_credential::dsl::totp_secret_nonce.eq(Some(&$totp.secret_nonce)),
                    manager_credential::dsl::totp_secret_format_version
                        .eq(Some($totp.secret_format_version)),
                    manager_credential::dsl::totp_secret_key_fingerprint
                        .eq(Some(&$totp.secret_key_fingerprint)),
                    manager_credential::dsl::totp_last_accepted_step
                        .eq(Some($totp.last_accepted_step)),
                    manager_credential::dsl::totp_enabled_at.eq(Some($totp.enabled_at)),
                    manager_credential::dsl::updated_at.eq($now),
                ))
                .returning(ManagerCredentialDb::as_returning());
                diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(query, &mut *$conn)
                    .await
                    .optional()
            }
        }
        .map_err(|error| storage_error("TOTP credential install failed", error))?;
        let credential = require_lifecycle_update_async!($conn, $expected_epoch, updated).from_db();
        let query = diesel::delete(manager_totp_recovery_code::table);
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map_err(|error| storage_error("old recovery code deletion failed", error))?;
        let recovery_rows = $recovery_codes
            .iter()
            .map(NewManagerTotpRecoveryCodeDb::from_new)
            .collect::<Vec<_>>();
        for recovery_row in &recovery_rows {
            let query = diesel::insert_into(manager_totp_recovery_code::table).values(recovery_row);
            diesel_async::RunQueryDsl::execute(query, &mut *$conn)
                .await
                .map_err(|error| storage_error("recovery code replacement failed", error))?;
        }
        let revoked_sessions = revoke_active_async!($conn, $now, $revoke_reason)?;
        let session = insert_session_async!($conn, $new_session)?;
        Ok(ManagerCredentialSessionMutation {
            credential,
            session,
            revoked_sessions,
        })
    }};
}

macro_rules! disable_totp_async_body {
    ($conn:expr, $expected_epoch:expr, $new_epoch:expr, $new_session:expr, $now:expr, $revoke_reason:expr) => {{
        let query = diesel::update(
            manager_credential::table.filter(
                manager_credential::dsl::singleton_id
                    .eq(1_i16)
                    .and(manager_credential::dsl::credential_epoch.eq($expected_epoch))
                    .and(manager_credential::dsl::totp_secret_ciphertext.is_not_null()),
            ),
        )
        .set((
            manager_credential::dsl::credential_epoch.eq($new_epoch),
            manager_credential::dsl::totp_secret_ciphertext.eq(Option::<Vec<u8>>::None),
            manager_credential::dsl::totp_secret_nonce.eq(Option::<Vec<u8>>::None),
            manager_credential::dsl::totp_secret_format_version.eq(Option::<i32>::None),
            manager_credential::dsl::totp_secret_key_fingerprint.eq(Option::<String>::None),
            manager_credential::dsl::totp_last_accepted_step.eq(Option::<i64>::None),
            manager_credential::dsl::totp_enabled_at.eq(Option::<i64>::None),
            manager_credential::dsl::updated_at.eq($now),
        ))
        .returning(ManagerCredentialDb::as_returning());
        let updated =
            diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| storage_error("TOTP disable failed", error))?;
        let credential = require_lifecycle_update_async!($conn, $expected_epoch, updated).from_db();
        let query = diesel::delete(manager_totp_recovery_code::table);
        diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map_err(|error| storage_error("recovery code deletion failed", error))?;
        let revoked_sessions = revoke_active_async!($conn, $now, $revoke_reason)?;
        let session = insert_session_async!($conn, $new_session)?;
        Ok(ManagerCredentialSessionMutation {
            credential,
            session,
            revoked_sessions,
        })
    }};
}

macro_rules! consume_recovery_async_body {
    ($conn:expr, $expected_epoch:expr, $code_id:expr, $expected_verifier:expr, $now:expr, $revoke_reason:expr) => {{
        let active_credential = manager_credential::table.filter(
            manager_credential::dsl::singleton_id
                .eq(1_i16)
                .and(manager_credential::dsl::credential_epoch.eq($expected_epoch))
                .and(manager_credential::dsl::totp_secret_ciphertext.is_not_null()),
        );
        let query = diesel::delete(
            manager_totp_recovery_code::table.filter(
                manager_totp_recovery_code::dsl::code_id
                    .eq($code_id)
                    .and(manager_totp_recovery_code::dsl::code_verifier.eq($expected_verifier))
                    .and(diesel::dsl::exists(active_credential)),
            ),
        );
        let deleted = diesel_async::RunQueryDsl::execute(query, &mut *$conn)
            .await
            .map_err(|error| storage_error("recovery code consumption failed", error))?;
        if deleted != 1 {
            let query = manager_credential::table
                .filter(manager_credential::dsl::singleton_id.eq(1_i16))
                .select((
                    manager_credential::dsl::credential_epoch,
                    manager_credential::dsl::totp_secret_ciphertext.is_not_null(),
                ));
            let state = diesel_async::RunQueryDsl::first::<(String, bool)>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| storage_error("recovery conflict lookup failed", error))?;
            return match state {
                Some((epoch, _)) if epoch.as_str() != $expected_epoch.as_str() => {
                    Err(ManagerCredentialRepositoryError::EpochConflict)
                }
                Some((_, false)) | None => Err(ManagerCredentialRepositoryError::StateConflict),
                Some((_, true)) => Err(ManagerCredentialRepositoryError::RecoveryCodeConflict),
            };
        }
        let revoked_sessions = revoke_active_async!($conn, $now, $revoke_reason)?;
        Ok(ManagerRecoveryStartMutation { revoked_sessions })
    }};
}

impl ManagerCredential {
    pub fn totp_secret(&self) -> Option<ManagerTotpSecret> {
        match (
            self.totp_secret_ciphertext.as_ref(),
            self.totp_secret_nonce.as_ref(),
            self.totp_secret_format_version,
            self.totp_secret_key_fingerprint.as_ref(),
            self.totp_last_accepted_step,
            self.totp_enabled_at,
        ) {
            (
                Some(secret_ciphertext),
                Some(secret_nonce),
                Some(secret_format_version),
                Some(secret_key_fingerprint),
                Some(last_accepted_step),
                Some(enabled_at),
            ) => Some(ManagerTotpSecret {
                secret_ciphertext: secret_ciphertext.clone(),
                secret_nonce: secret_nonce.clone(),
                secret_format_version,
                secret_key_fingerprint: secret_key_fingerprint.clone(),
                last_accepted_step,
                enabled_at,
            }),
            _ => None,
        }
    }

    pub async fn load(
        database: &DatabaseRuntime,
    ) -> Result<Option<Self>, ManagerCredentialRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = manager_credential::table
                            .filter(manager_credential::dsl::singleton_id.eq(1_i16))
                            .select(ManagerCredentialDb::as_select());
                        diesel_async::RunQueryDsl::first::<ManagerCredentialDb>(query, &mut **conn)
                            .await
                            .optional()
                            .map(|row| row.map(ManagerCredentialDb::from_db))
                            .map_err(|error| storage_error("load failed", error))
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_totp_secret_for_test(
        database: &DatabaseRuntime,
        totp: ManagerTotpSecret,
    ) -> Result<(), ManagerCredentialRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_credential::table
                                .filter(manager_credential::dsl::singleton_id.eq(1_i16)),
                        )
                        .set((
                            manager_credential::dsl::totp_secret_ciphertext
                                .eq(Some(totp.secret_ciphertext)),
                            manager_credential::dsl::totp_secret_nonce.eq(Some(totp.secret_nonce)),
                            manager_credential::dsl::totp_secret_format_version
                                .eq(Some(totp.secret_format_version)),
                            manager_credential::dsl::totp_secret_key_fingerprint
                                .eq(Some(totp.secret_key_fingerprint)),
                            manager_credential::dsl::totp_last_accepted_step
                                .eq(Some(totp.last_accepted_step)),
                            manager_credential::dsl::totp_enabled_at.eq(Some(totp.enabled_at)),
                        ));
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                storage_error("test TOTP fixture update failed", error)
                            })?;
                        if updated == 1 {
                            Ok(())
                        } else {
                            Err(ManagerCredentialRepositoryError::StateConflict)
                        }
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn corrupt_totp_ciphertext_for_test(
        database: &DatabaseRuntime,
    ) -> Result<(), ManagerCredentialRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_credential::table
                                .filter(manager_credential::dsl::singleton_id.eq(1_i16)),
                        )
                        .set(manager_credential::dsl::totp_secret_ciphertext.eq(Some(vec![1_u8])));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| storage_error("test TOTP corruption failed", error))
                    })
                })
            })
            .await
    }

    pub async fn insert_once(
        database: &DatabaseRuntime,
        new_credential: NewManagerCredential,
    ) -> Result<Self, ManagerCredentialRepositoryError> {
        validate_new_credential(&new_credential)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(manager_credential::table)
                            .values(NewManagerCredentialDb::from_new(&new_credential))
                            .returning(ManagerCredentialDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(ManagerCredentialDb::from_db)
                        .map_err(map_insert_error)
                    })
                })
            })
            .await
    }

    /// Inserts deliberately malformed credential data for startup fail-closed tests.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn insert_unchecked_for_test(
        database: &DatabaseRuntime,
        new_credential: NewManagerCredential,
    ) -> Result<Self, ManagerCredentialRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(manager_credential::table)
                            .values(NewManagerCredentialDb::from_new(&new_credential))
                            .returning(ManagerCredentialDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(ManagerCredentialDb::from_db)
                        .map_err(map_insert_error)
                    })
                })
            })
            .await
    }

    pub async fn rotate_if_epoch(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        rotated: RotatedManagerCredential,
    ) -> Result<Self, ManagerCredentialRepositoryError> {
        validate_rotated_credential(&rotated)?;
        let expected_epoch = expected_epoch.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_credential::table.filter(
                                manager_credential::dsl::singleton_id.eq(1_i16).and(
                                    manager_credential::dsl::credential_epoch.eq(&expected_epoch),
                                ),
                            ),
                        )
                        .set((
                            manager_credential::dsl::password_verifier
                                .eq(rotated.password_verifier),
                            manager_credential::dsl::credential_epoch.eq(rotated.credential_epoch),
                            manager_credential::dsl::updated_at.eq(rotated.now),
                        ))
                        .returning(ManagerCredentialDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| storage_error("rotation failed", error))?
                        .map(ManagerCredentialDb::from_db)
                        .ok_or(ManagerCredentialRepositoryError::EpochConflict)
                    })
                })
            })
            .await
    }

    pub async fn advance_totp_step_if_newer(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        matched_step: i64,
        now: i64,
    ) -> Result<Self, ManagerCredentialRepositoryError> {
        let expected_epoch = expected_epoch.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(
                            manager_credential::table.filter(
                                manager_credential::dsl::singleton_id
                                    .eq(1_i16)
                                    .and(
                                        manager_credential::dsl::credential_epoch
                                            .eq(&expected_epoch),
                                    )
                                    .and(
                                        manager_credential::dsl::totp_secret_ciphertext
                                            .is_not_null(),
                                    )
                                    .and(manager_credential::dsl::totp_secret_nonce.is_not_null())
                                    .and(
                                        manager_credential::dsl::totp_secret_format_version
                                            .is_not_null(),
                                    )
                                    .and(
                                        manager_credential::dsl::totp_secret_key_fingerprint
                                            .is_not_null(),
                                    )
                                    .and(
                                        manager_credential::dsl::totp_last_accepted_step
                                            .lt(matched_step),
                                    )
                                    .and(manager_credential::dsl::totp_enabled_at.is_not_null()),
                            ),
                        )
                        .set((
                            manager_credential::dsl::totp_last_accepted_step.eq(Some(matched_step)),
                            manager_credential::dsl::updated_at.eq(now),
                        ))
                        .returning(ManagerCredentialDb::as_returning());
                        let updated = diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| storage_error("TOTP step advance failed", error))?;
                        if let Some(updated) = updated {
                            return Ok(updated.from_db());
                        }
                        let query = manager_credential::table
                            .filter(manager_credential::dsl::singleton_id.eq(1_i16))
                            .select((
                                manager_credential::dsl::credential_epoch,
                                manager_credential::dsl::totp_last_accepted_step,
                            ));
                        let current = diesel_async::RunQueryDsl::first::<(String, Option<i64>)>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            storage_error("TOTP step conflict lookup failed", error)
                        })?;
                        match current {
                            Some((epoch, _)) if epoch != expected_epoch => {
                                Err(ManagerCredentialRepositoryError::EpochConflict)
                            }
                            Some((_, Some(_))) => {
                                Err(ManagerCredentialRepositoryError::TotpStepConflict)
                            }
                            _ => Err(ManagerCredentialRepositoryError::StateConflict),
                        }
                    })
                })
            })
            .await
    }

    pub async fn bootstrap_with_session(
        database: &DatabaseRuntime,
        new_credential: NewManagerCredential,
        new_session: NewManagerAuthInstance,
        revoke_reason: &str,
    ) -> Result<ManagerCredentialSessionMutation, ManagerCredentialRepositoryError> {
        validate_new_credential(&new_credential)?;
        validate_new_session(&new_credential.credential_epoch, &new_session)?;
        let revoke_reason = revoke_reason.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    use diesel_async::AsyncConnection;
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            use crate::_postgres_schema::{
                                manager_auth_instance, manager_credential,
                            };
                            use crate::manager_auth::instance::_postgres_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _postgres_model::{ManagerCredentialDb, NewManagerCredentialDb};
                            conn.transaction(async move |conn| {
                                let query = diesel::insert_into(manager_credential::table)
                                    .values(NewManagerCredentialDb::from_new(&new_credential))
                                    .returning(ManagerCredentialDb::as_returning());
                                let credential =
                                    diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                                        query, &mut *conn,
                                    )
                                    .await
                                    .map(ManagerCredentialDb::from_db)
                                    .map_err(map_insert_error)?;
                                let revoked_sessions =
                                    revoke_active_async!(conn, new_credential.now, &revoke_reason)?;
                                let session = insert_session_async!(conn, &new_session)?;
                                Ok(ManagerCredentialSessionMutation {
                                    credential,
                                    session,
                                    revoked_sessions,
                                })
                            })
                            .await
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            use crate::_sqlite_schema::{
                                manager_auth_instance, manager_credential,
                            };
                            use crate::manager_auth::instance::_sqlite_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _sqlite_model::{ManagerCredentialDb, NewManagerCredentialDb};
                            conn.transaction(async move |conn| {
                                let query = diesel::insert_into(manager_credential::table)
                                    .values(NewManagerCredentialDb::from_new(&new_credential))
                                    .returning(ManagerCredentialDb::as_returning());
                                let credential =
                                    diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                                        query, &mut *conn,
                                    )
                                    .await
                                    .map(ManagerCredentialDb::from_db)
                                    .map_err(map_insert_error)?;
                                let revoked_sessions =
                                    revoke_active_async!(conn, new_credential.now, &revoke_reason)?;
                                let session = insert_session_async!(conn, &new_session)?;
                                Ok(ManagerCredentialSessionMutation {
                                    credential,
                                    session,
                                    revoked_sessions,
                                })
                            })
                            .await
                        }
                    }
                })
            })
            .await
    }

    pub async fn rotate_with_session(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        rotated: RotatedManagerCredential,
        new_session: NewManagerAuthInstance,
        revoke_reason: &str,
    ) -> Result<ManagerCredentialSessionMutation, ManagerCredentialRepositoryError> {
        validate_rotated_credential(&rotated)?;
        validate_new_session(&rotated.credential_epoch, &new_session)?;
        let expected_epoch = expected_epoch.to_string();
        let revoke_reason = revoke_reason.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    use diesel_async::AsyncConnection;
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            use crate::_postgres_schema::{
                                manager_auth_instance, manager_credential,
                            };
                            use crate::manager_auth::instance::_postgres_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _postgres_model::ManagerCredentialDb;
                            conn.transaction(async move |conn| {
                                let query = diesel::update(
                                    manager_credential::table.filter(
                                        manager_credential::dsl::singleton_id.eq(1_i16).and(
                                            manager_credential::dsl::credential_epoch
                                                .eq(&expected_epoch),
                                        ),
                                    ),
                                )
                                .set((
                                    manager_credential::dsl::password_verifier
                                        .eq(&rotated.password_verifier),
                                    manager_credential::dsl::credential_epoch
                                        .eq(&rotated.credential_epoch),
                                    manager_credential::dsl::updated_at.eq(rotated.now),
                                ))
                                .returning(ManagerCredentialDb::as_returning());
                                let credential =
                                    diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                                        query, &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|error| storage_error("rotation failed", error))?
                                    .ok_or(ManagerCredentialRepositoryError::EpochConflict)?
                                    .from_db();
                                let revoked_sessions =
                                    revoke_active_async!(conn, rotated.now, &revoke_reason)?;
                                let session = insert_session_async!(conn, &new_session)?;
                                Ok(ManagerCredentialSessionMutation {
                                    credential,
                                    session,
                                    revoked_sessions,
                                })
                            })
                            .await
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            use crate::_sqlite_schema::{
                                manager_auth_instance, manager_credential,
                            };
                            use crate::manager_auth::instance::_sqlite_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _sqlite_model::ManagerCredentialDb;
                            conn.transaction(async move |conn| {
                                let query = diesel::update(
                                    manager_credential::table.filter(
                                        manager_credential::dsl::singleton_id.eq(1_i16).and(
                                            manager_credential::dsl::credential_epoch
                                                .eq(&expected_epoch),
                                        ),
                                    ),
                                )
                                .set((
                                    manager_credential::dsl::password_verifier
                                        .eq(&rotated.password_verifier),
                                    manager_credential::dsl::credential_epoch
                                        .eq(&rotated.credential_epoch),
                                    manager_credential::dsl::updated_at.eq(rotated.now),
                                ))
                                .returning(ManagerCredentialDb::as_returning());
                                let credential =
                                    diesel_async::RunQueryDsl::get_result::<ManagerCredentialDb>(
                                        query, &mut *conn,
                                    )
                                    .await
                                    .optional()
                                    .map_err(|error| storage_error("rotation failed", error))?
                                    .ok_or(ManagerCredentialRepositoryError::EpochConflict)?
                                    .from_db();
                                let revoked_sessions =
                                    revoke_active_async!(conn, rotated.now, &revoke_reason)?;
                                let session = insert_session_async!(conn, &new_session)?;
                                Ok(ManagerCredentialSessionMutation {
                                    credential,
                                    session,
                                    revoked_sessions,
                                })
                            })
                            .await
                        }
                    }
                })
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn install_totp_with_session(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        expected_state: ExpectedManagerTotpState,
        new_epoch: &str,
        totp: ManagerTotpSecret,
        recovery_codes: Vec<NewManagerTotpRecoveryCode>,
        new_session: NewManagerAuthInstance,
        now: i64,
        revoke_reason: &str,
    ) -> Result<ManagerCredentialSessionMutation, ManagerCredentialRepositoryError> {
        validate_totp_lifecycle_input(new_epoch, &totp, &recovery_codes, &new_session)?;
        let expected_epoch = expected_epoch.to_string();
        let new_epoch = new_epoch.to_string();
        let revoke_reason = revoke_reason.to_string();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            use diesel_async::AsyncConnection;
            match connection {
                RuntimeConnection::Postgres(conn) => {
                    use crate::_postgres_schema::{manager_auth_instance, manager_credential, manager_totp_recovery_code};
                    use crate::manager_auth::instance::_postgres_model::{NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb};
                    use crate::manager_auth::recovery::_postgres_model::NewManagerTotpRecoveryCodeDb;
                    use _postgres_model::ManagerCredentialDb;
                    conn.transaction(async move |conn| {
                        install_totp_async_body!(conn, &expected_epoch, expected_state, &new_epoch, &totp, &recovery_codes, &new_session, now, &revoke_reason)
                    }).await
                }
                RuntimeConnection::Sqlite(conn) => {
                    use crate::_sqlite_schema::{manager_auth_instance, manager_credential, manager_totp_recovery_code};
                    use crate::manager_auth::instance::_sqlite_model::{NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb};
                    use crate::manager_auth::recovery::_sqlite_model::NewManagerTotpRecoveryCodeDb;
                    use _sqlite_model::ManagerCredentialDb;
                    conn.transaction(async move |conn| {
                        install_totp_async_body!(conn, &expected_epoch, expected_state, &new_epoch, &totp, &recovery_codes, &new_session, now, &revoke_reason)
                    }).await
                }
            }
        })).await
    }

    pub async fn disable_totp_with_session(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        new_epoch: &str,
        new_session: NewManagerAuthInstance,
        now: i64,
        revoke_reason: &str,
    ) -> Result<ManagerCredentialSessionMutation, ManagerCredentialRepositoryError> {
        validate_new_session(new_epoch, &new_session)?;
        let expected_epoch = expected_epoch.to_string();
        let new_epoch = new_epoch.to_string();
        let revoke_reason = revoke_reason.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    use diesel_async::AsyncConnection;
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            use crate::_postgres_schema::{
                                manager_auth_instance, manager_credential,
                                manager_totp_recovery_code,
                            };
                            use crate::manager_auth::instance::_postgres_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _postgres_model::ManagerCredentialDb;
                            conn.transaction(async move |conn| {
                                disable_totp_async_body!(
                                    conn,
                                    &expected_epoch,
                                    &new_epoch,
                                    &new_session,
                                    now,
                                    &revoke_reason
                                )
                            })
                            .await
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            use crate::_sqlite_schema::{
                                manager_auth_instance, manager_credential,
                                manager_totp_recovery_code,
                            };
                            use crate::manager_auth::instance::_sqlite_model::{
                                NewStoredManagerAuthInstanceDb, StoredManagerAuthInstanceDb,
                            };
                            use _sqlite_model::ManagerCredentialDb;
                            conn.transaction(async move |conn| {
                                disable_totp_async_body!(
                                    conn,
                                    &expected_epoch,
                                    &new_epoch,
                                    &new_session,
                                    now,
                                    &revoke_reason
                                )
                            })
                            .await
                        }
                    }
                })
            })
            .await
    }

    pub async fn consume_recovery_code_and_revoke_sessions(
        database: &DatabaseRuntime,
        expected_epoch: &str,
        code_id: &str,
        expected_verifier: &str,
        now: i64,
        revoke_reason: &str,
    ) -> Result<ManagerRecoveryStartMutation, ManagerCredentialRepositoryError> {
        validate_manager_recovery_code_record(code_id, expected_verifier, now).map_err(
            |error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()),
        )?;
        let expected_epoch = expected_epoch.to_string();
        let code_id = code_id.to_string();
        let expected_verifier = expected_verifier.to_string();
        let revoke_reason = revoke_reason.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    use diesel_async::AsyncConnection;
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            use crate::_postgres_schema::{
                                manager_auth_instance, manager_credential,
                                manager_totp_recovery_code,
                            };
                            conn.transaction(async move |conn| {
                                consume_recovery_async_body!(
                                    conn,
                                    &expected_epoch,
                                    &code_id,
                                    &expected_verifier,
                                    now,
                                    &revoke_reason
                                )
                            })
                            .await
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            use crate::_sqlite_schema::{
                                manager_auth_instance, manager_credential,
                                manager_totp_recovery_code,
                            };
                            conn.transaction(async move |conn| {
                                consume_recovery_async_body!(
                                    conn,
                                    &expected_epoch,
                                    &code_id,
                                    &expected_verifier,
                                    now,
                                    &revoke_reason
                                )
                            })
                            .await
                        }
                    }
                })
            })
            .await
    }
}

const RECOVERY_CODE_COUNT: usize = 10;

fn validate_new_credential(
    credential: &NewManagerCredential,
) -> Result<(), ManagerCredentialRepositoryError> {
    validate_manager_credential_fields(&credential.password_verifier, &credential.credential_epoch)
        .map_err(|error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()))?;
    if credential.now < 0 {
        return Err(ManagerCredentialRepositoryError::ContractViolation(
            "manager credential timestamp must be non-negative Unix seconds".to_string(),
        ));
    }
    Ok(())
}

fn validate_rotated_credential(
    credential: &RotatedManagerCredential,
) -> Result<(), ManagerCredentialRepositoryError> {
    validate_manager_credential_fields(&credential.password_verifier, &credential.credential_epoch)
        .map_err(|error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()))?;
    if credential.now < 0 {
        return Err(ManagerCredentialRepositoryError::ContractViolation(
            "manager credential timestamp must be non-negative Unix seconds".to_string(),
        ));
    }
    Ok(())
}

fn validate_new_session(
    new_epoch: &str,
    new_session: &NewManagerAuthInstance,
) -> Result<(), ManagerCredentialRepositoryError> {
    validate_manager_credential_epoch(new_epoch)
        .map_err(|error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()))?;
    if new_session.manager_id != MANAGER_ID
        || new_session.manager_subject != MANAGER_SUBJECT
        || new_session.credential_epoch != new_epoch
        || new_session.revoked_at.is_some()
        || new_session.revoked_reason.is_some()
    {
        return Err(ManagerCredentialRepositoryError::ContractViolation(
            "new session must be active and bound to the replacement manager credential epoch"
                .to_string(),
        ));
    }
    Ok(())
}

fn validate_totp_lifecycle_input(
    new_epoch: &str,
    totp: &ManagerTotpSecret,
    recovery_codes: &[NewManagerTotpRecoveryCode],
    new_session: &NewManagerAuthInstance,
) -> Result<(), ManagerCredentialRepositoryError> {
    validate_new_session(new_epoch, new_session)?;
    validate_manager_credential_epoch(new_epoch)
        .map_err(|error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()))?;
    validate_manager_totp_envelope(
        &totp.secret_ciphertext,
        &totp.secret_nonce,
        totp.secret_format_version,
        &totp.secret_key_fingerprint,
        totp.last_accepted_step,
        totp.enabled_at,
    )
    .map_err(|error| ManagerCredentialRepositoryError::ContractViolation(error.to_string()))?;
    if recovery_codes.len() != RECOVERY_CODE_COUNT {
        return Err(ManagerCredentialRepositoryError::ContractViolation(
            "TOTP lifecycle must install exactly ten recovery code verifiers".to_string(),
        ));
    }
    let mut code_ids = recovery_codes
        .iter()
        .map(|code| code.code_id.as_str())
        .collect::<Vec<_>>();
    code_ids.sort_unstable();
    if code_ids.windows(2).any(|window| window[0] == window[1]) {
        return Err(ManagerCredentialRepositoryError::ContractViolation(
            "TOTP recovery code identifiers must be unique".to_string(),
        ));
    }
    for code in recovery_codes {
        validate_manager_recovery_code_record(&code.code_id, &code.code_verifier, code.created_at)
            .map_err(|error| {
                ManagerCredentialRepositoryError::ContractViolation(error.to_string())
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
