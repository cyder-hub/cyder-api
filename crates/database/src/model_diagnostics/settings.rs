use diesel::prelude::*;
use thiserror::Error;

use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationId, OperationKind, OperationTarget};

use crate::{
    DbResult, db_object,
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

const SETTINGS_ID: i16 = 1;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DiagnosticSettings {
    pub default_api_key_id: Option<i64>,
    pub revision: i64,
    pub updated_at: i64,
}

db_object! {
    #[derive(Queryable, Selectable, Identifiable)]
    #[diesel(table_name = diagnostic_settings)]
    pub struct StoredDiagnosticSettings {
        pub id: i16,
        pub default_api_key_id: Option<i64>,
        pub revision: i64,
        pub updated_at: i64,
    }
}

impl StoredDiagnosticSettings {
    fn into_domain(self) -> DbResult<DiagnosticSettings> {
        if self.id != SETTINGS_ID || self.revision < 0 || self.updated_at < 0 {
            return Err(PersistenceError::InternalServerError(Some(
                "diagnostic settings violate the single-row persistence contract".to_string(),
            )));
        }
        Ok(DiagnosticSettings {
            default_api_key_id: self.default_api_key_id,
            revision: self.revision,
            updated_at: self.updated_at,
        })
    }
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

pub struct DiagnosticSettingsRepository;

impl DiagnosticSettingsRepository {
    pub async fn get(
        database: &DatabaseRuntime,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<StoredDiagnosticSettingsDb>(
                            diagnostic_settings::table
                                .filter(diagnostic_settings::dsl::id.eq(SETTINGS_ID))
                                .select(StoredDiagnosticSettingsDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(StoredDiagnosticSettingsDb::from_db)
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to load diagnostic settings: {error}"
                            )))
                        })?
                        .into_domain()
                    })
                })
            })
            .await
            .map_err(Into::into)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        expected_revision: i64,
        default_api_key_id: Option<i64>,
        updated_at: i64,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        Self::update_internal(
            database,
            expected_revision,
            default_api_key_id,
            updated_at,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_audited(
        database: &DatabaseRuntime,
        expected_revision: i64,
        default_api_key_id: Option<i64>,
        updated_at: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        Self::update_internal(
            database,
            expected_revision,
            default_api_key_id,
            updated_at,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn update_internal(
        database: &DatabaseRuntime,
        expected_revision: i64,
        default_api_key_id: Option<i64>,
        updated_at: i64,
        audit: MutationAudit,
    ) -> Result<DiagnosticSettings, DiagnosticSettingsRepositoryError> {
        if expected_revision < 0 || updated_at < 0 || default_api_key_id.is_some_and(|id| id <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "diagnostic settings update is invalid".into(),
            ))
            .into());
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, {
                use diesel_async::AsyncConnection;
                conn.transaction::<DiagnosticSettings, DiagnosticSettingsRepositoryError, _>(async move |conn| {
                    // Lock the actual singleton before CAS, reload and append.
                    // It serializes both backends without changing this command's
                    // existing revision increment for repeated selections.
                    let locked = diesel_async::RunQueryDsl::execute(
                        diesel::update(diagnostic_settings::table.filter(diagnostic_settings::dsl::id.eq(SETTINGS_ID)))
                            .set(diagnostic_settings::dsl::updated_at.eq(diagnostic_settings::dsl::updated_at)),
                        &mut *conn,
                    ).await?;
                    if locked != 1 { return Err(PersistenceError::InternalServerError(None).into()); }
                    let current = diesel_async::RunQueryDsl::first::<StoredDiagnosticSettingsDb>(
                        diagnostic_settings::table.filter(diagnostic_settings::dsl::id.eq(SETTINGS_ID))
                            .select(StoredDiagnosticSettingsDb::as_select()), &mut *conn,
                    ).await.map(StoredDiagnosticSettingsDb::from_db)?.into_domain()?;
                    if current.revision != expected_revision {
                        return Err(DiagnosticSettingsRepositoryError::RevisionConflict { expected_revision, actual_revision: current.revision });
                    }
                    let revision = expected_revision.checked_add(1).ok_or(DiagnosticSettingsRepositoryError::RevisionConflict { expected_revision, actual_revision: current.revision })?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::update(diagnostic_settings::table.filter(diagnostic_settings::dsl::id.eq(SETTINGS_ID)).filter(diagnostic_settings::dsl::revision.eq(expected_revision)))
                            .set((diagnostic_settings::dsl::default_api_key_id.eq(default_api_key_id), diagnostic_settings::dsl::revision.eq(revision), diagnostic_settings::dsl::updated_at.eq(updated_at))),
                        &mut *conn,
                    ).await?;
                    if changed != 1 { return Err(DiagnosticSettingsRepositoryError::RevisionConflict { expected_revision, actual_revision: current.revision }); }
                    let stored = diesel_async::RunQueryDsl::first::<StoredDiagnosticSettingsDb>(
                        diagnostic_settings::table.filter(diagnostic_settings::dsl::id.eq(SETTINGS_ID)).select(StoredDiagnosticSettingsDb::as_select()), &mut *conn,
                    ).await.map(StoredDiagnosticSettingsDb::from_db)?.into_domain()?;
                    audit.require(OperationKind::DiagnosticSettingsUpdate, OperationTarget::DiagnosticSettings {}, Some(stored.revision))?;
                    let consumer_key_id = stored.default_api_key_id.map(OperationId::new).transpose()
                        .map_err(|_| PersistenceError::InternalServerError(None))?;
                    audit.require_summary(&AuditSummary::DiagnosticSettings { consumer_key_id })?;
                    append_mutation_audit!(conn, audit);
                    Ok(stored)
                }).await
            })
        })).await
    }
}

#[cfg(test)]
mod tests {
    use cyder_domain::{credit::AccountCurrency, enums::Action};

    use crate::{
        TestDatabase,
        api_key::{ApiKeyRepository, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload},
    };

    use super::*;

    fn key_payload(name: &str) -> CreateApiKeyPayload {
        CreateApiKeyPayload {
            name: name.to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                AccountCurrency::Usd,
            ),
        }
    }

    async fn exercise_settings_contract(database: &TestDatabase) {
        let initial = DiagnosticSettingsRepository::get(database.runtime().as_ref())
            .await
            .unwrap();
        assert_eq!(initial.default_api_key_id, None);
        assert_eq!(initial.revision, 0);

        let key = ApiKeyRepository::create_test_aggregate(
            database.runtime().as_ref(),
            &key_payload("diagnostic consumer"),
        )
        .await
        .unwrap();
        let selected = DiagnosticSettingsRepository::update(
            database.runtime().as_ref(),
            initial.revision,
            Some(key.detail.id),
            100,
        )
        .await
        .unwrap();
        assert_eq!(selected.default_api_key_id, Some(key.detail.id));
        assert_eq!(selected.revision, 1);
        assert_eq!(selected.updated_at, 100);

        assert_eq!(
            DiagnosticSettingsRepository::update(
                database.runtime().as_ref(),
                initial.revision,
                None,
                101,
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
            102,
        )
        .await
        .unwrap();
        assert_eq!(cleared.default_api_key_id, None);
        assert_eq!(cleared.revision, 2);
    }

    #[tokio::test]
    async fn sqlite_diagnostic_settings_are_single_row_and_revision_guarded() {
        let database =
            TestDatabase::new_sqlite_source16_default("diagnostic-settings.sqlite").await;
        exercise_settings_contract(&database).await;
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    async fn postgres17_diagnostic_settings_match_sqlite_contract() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
            "CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL 17 test database",
        );
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_schema_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        exercise_settings_contract(&database).await;
    }
}
