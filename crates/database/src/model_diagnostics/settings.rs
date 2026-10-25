use cyder_domain::system_setting::{SystemSetting, SystemSettingKey, SystemSettingValue};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    system_setting::{SystemSettingRepository, SystemSettingRepositoryError},
};

const KEY: SystemSettingKey = SystemSettingKey::DiagnosticConsumerKeyId;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DiagnosticSettings {
    pub default_api_key_id: Option<i64>,
    pub revision: i64,
    pub updated_at: i64,
}

fn project(
    setting: SystemSetting,
) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
    let SystemSettingValue::DiagnosticConsumerKeyId(default_api_key_id) = setting.value() else {
        return Err(SystemSettingRepositoryError::Inconsistent(KEY.as_str()).into());
    };
    Ok(DiagnosticSettings {
        default_api_key_id,
        revision: setting.revision(),
        updated_at: setting.updated_at(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DiagnosticSettingsRepositoryError {
    #[error("diagnostic settings revision changed before commit")]
    RevisionConflict {
        expected_revision: i64,
        actual_revision: i64,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for DiagnosticSettingsRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        PersistenceError::from(error).into()
    }
}

impl From<SystemSettingRepositoryError> for DiagnosticSettingsRepositoryError {
    fn from(error: SystemSettingRepositoryError) -> Self {
        match error {
            SystemSettingRepositoryError::Database(error) => Self::from(error),
            SystemSettingRepositoryError::Runtime(error) => Self::Persistence(error),
            SystemSettingRepositoryError::Invalid(error) => {
                PersistenceError::ParamInvalid(Some(error.to_string())).into()
            }
            SystemSettingRepositoryError::Inconsistent(_) => PersistenceError::DatabaseFatal(Some(
                "diagnostic consumer setting is missing or inconsistent".into(),
            ))
            .into(),
        }
    }
}

pub struct DiagnosticSettingsRepository;

impl DiagnosticSettingsRepository {
    pub async fn get(
        database: &DatabaseRuntime,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        project(SystemSettingRepository::get(database, KEY).await?)
    }

    pub async fn update(
        database: &DatabaseRuntime,
        expected_revision: i64,
        default_api_key_id: Option<i64>,
        updated_at: i64,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        Self::update_with_previous(database, expected_revision, default_api_key_id, updated_at)
            .await
            .map(|(_, current)| current)
    }

    /// The previous selection is captured under the same lock as the CAS.
    pub async fn update_with_previous(
        database: &DatabaseRuntime,
        expected_revision: i64,
        default_api_key_id: Option<i64>,
        updated_at: i64,
    ) -> Result<(DiagnosticSettings, DiagnosticSettings), DiagnosticSettingsRepositoryError> {
        if expected_revision < 0 || updated_at < 0 || default_api_key_id.is_some_and(|id| id <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "diagnostic settings update is invalid".into(),
            ))
            .into());
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(DiagnosticSettingsRepositoryError),
                        async move |conn| {
                            let current = crate::system_setting::lock_setting!(conn, KEY);
                            if current.revision() != expected_revision {
                                return Err(DiagnosticSettingsRepositoryError::RevisionConflict {
                                    expected_revision,
                                    actual_revision: current.revision(),
                                });
                            }
                            let previous = project(current)?;
                            let next = crate::system_setting::write_setting!(
                                conn,
                                current,
                                expected_revision,
                                updated_at,
                                SystemSettingValue::DiagnosticConsumerKeyId(default_api_key_id)
                            );
                            Ok((previous, project(next)?))
                        }
                    )
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};

    use crate::{
        TestDatabase,
        api_key::ApiKeyIssuance,
        user::{CreateUserKeyInput, UserKeyRepository},
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };

    use super::*;

    async fn key(database: &TestDatabase, name: &str, now: i64) -> i64 {
        let owner = UserAuthRepository::create_user(database, CreateAuthenticatedUserInput {
            username: name.replace(' ', "_"), nickname: name.into(), currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: now,
        }).await.unwrap();
        let id = database.runtime().id_generator().generate_id();
        UserKeyRepository::issue(
            database,
            CreateUserKeyInput {
                user_id: owner.user_id,
                name: name.into(),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: now,
            },
            &ApiKeyIssuance::new(id, &format!("synthetic-diagnostic-consumer-{id}"), None),
        )
        .await
        .unwrap()
        .id
    }

    async fn exercise_settings_contract(database: &TestDatabase) {
        let initial = DiagnosticSettingsRepository::get(database.runtime().as_ref())
            .await
            .unwrap();
        assert_eq!(initial.default_api_key_id, None);
        assert_eq!(initial.revision, 0);
        let now = initial.updated_at + 1;
        for invalid in ["0", "-1", "true", "{}", "[]", "1.5", "\"7\""] {
            assert!(database.execute_batch(format!("UPDATE system_setting SET value_json='{invalid}' WHERE setting_key='diagnostic.consumer_key_id'")).await.is_err(), "database accepted {invalid}");
            assert_eq!(
                DiagnosticSettingsRepository::get(database).await.unwrap(),
                initial
            );
        }
        let unrelated =
            SystemSettingRepository::get(database, SystemSettingKey::UserMaxKeysPerUser)
                .await
                .unwrap();

        let first = key(database, "diagnostic consumer", now).await;
        let selected = DiagnosticSettingsRepository::update(
            database.runtime().as_ref(),
            initial.revision,
            Some(first),
            now,
        )
        .await
        .unwrap();
        assert_eq!(selected.default_api_key_id, Some(first));
        assert_eq!(selected.revision, 1);
        assert_eq!(selected.updated_at, now);
        assert_eq!(
            DiagnosticSettingsRepository::update(
                database,
                selected.revision,
                selected.default_api_key_id,
                now + 1
            )
            .await
            .unwrap(),
            selected,
            "selecting the current Key must preserve both revision and timestamp"
        );
        assert!(
            DiagnosticSettingsRepository::update(database, selected.revision, None, now - 1)
                .await
                .is_err()
        );

        assert_eq!(
            DiagnosticSettingsRepository::update(
                database.runtime().as_ref(),
                initial.revision,
                None,
                now + 1,
            )
            .await,
            Err(DiagnosticSettingsRepositoryError::RevisionConflict {
                expected_revision: 0,
                actual_revision: 1,
            })
        );
        assert_eq!(
            DiagnosticSettingsRepository::get(database.runtime().as_ref())
                .await
                .unwrap(),
            selected,
            "a stale write must not change the selected identity"
        );

        let cleared = DiagnosticSettingsRepository::update(
            database.runtime().as_ref(),
            selected.revision,
            None,
            now + 2,
        )
        .await
        .unwrap();
        assert_eq!(cleared.default_api_key_id, None);
        assert_eq!(cleared.revision, 2);
        let second = key(database, "second consumer", now).await;
        let (one, two) = tokio::join!(
            DiagnosticSettingsRepository::update(database, cleared.revision, Some(first), now + 3),
            DiagnosticSettingsRepository::update(database, cleared.revision, Some(second), now + 3),
        );
        assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
        assert!(matches!(
            one.as_ref().err().or(two.as_ref().err()),
            Some(DiagnosticSettingsRepositoryError::RevisionConflict {
                expected_revision: 2,
                actual_revision: 3
            })
        ));
        let raced = DiagnosticSettingsRepository::get(database).await.unwrap();
        assert_eq!(raced.revision, 3);
        assert!(
            raced.default_api_key_id == Some(first) || raced.default_api_key_id == Some(second)
        );
        assert_eq!(
            SystemSettingRepository::get(database, SystemSettingKey::UserMaxKeysPerUser)
                .await
                .unwrap(),
            unrelated
        );
        database.execute_batch(format!("UPDATE system_setting SET revision={} WHERE setting_key='diagnostic.consumer_key_id'",i64::MAX)).await.unwrap();
        let exhausted = DiagnosticSettingsRepository::get(database).await.unwrap();
        assert_eq!(
            DiagnosticSettingsRepository::update(
                database,
                i64::MAX,
                exhausted.default_api_key_id,
                now + 4
            )
            .await
            .unwrap(),
            exhausted
        );
        assert!(
            DiagnosticSettingsRepository::update(database, i64::MAX, None, now + 4)
                .await
                .is_err()
        );
        assert_eq!(
            DiagnosticSettingsRepository::get(database).await.unwrap(),
            exhausted
        );
        database
            .execute_batch(
                "DELETE FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'",
            )
            .await
            .unwrap();
        assert!(DiagnosticSettingsRepository::get(database).await.is_err());
        assert!(
            DiagnosticSettingsRepository::update(database, 0, None, now + 5)
                .await
                .is_err()
        );
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn sqlite_diagnostic_settings_are_single_row_and_revision_guarded() {
        let database = TestDatabase::new_sqlite_default("diagnostic-settings.sqlite").await;
        exercise_settings_contract(&database).await;
    }

    #[tokio::test]
    #[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
    async fn postgres17_diagnostic_settings_match_sqlite_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
            "CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL 17 test database",
        );
        crate::test_support::source29::postgres::validate_url(&database_url).unwrap();
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            crate::test_support::source29::postgres::DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        exercise_settings_contract(&database).await;
    }
}
