use std::sync::Arc;

use crate::service::operation_audit::{OperationAuditService, VerifiedOperationActor};
use chrono::Utc;
use cyder_database::{
    api_key::ApiKeyRepository,
    error::PersistenceError,
    model_diagnostics::{
        DiagnosticSettings, DiagnosticSettingsRepository, DiagnosticSettingsRepositoryError,
    },
};
use cyder_domain::api_key::{ApiKey, ApiKeyAuthenticationState, classify_api_key_authentication};
use cyder_domain::operation_audit::records::{
    Changes, EntityId, FailureReason, FieldChange, OperationKind, PostCommitFailure, RecordContext,
    RecordTarget, SingleOutcome, TargetKind, UnknownReason, ValueChange,
};
use cyder_domain::user::UserOperation;
use serde::Serialize;
use thiserror::Error;

use super::{
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminMutationEffect, AdminMutationRunner},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticApiKeyAvailability {
    Unconfigured,
    Available,
    Disabled,
    Expired,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticApiKeyReference {
    pub id: i64,
    pub revision: i64,
    pub name: String,
    pub key_mask: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticSettingsView {
    pub default_api_key_id: Option<i64>,
    pub default_api_key: Option<DiagnosticApiKeyReference>,
    pub availability: DiagnosticApiKeyAvailability,
    pub revision: i64,
    pub updated_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateDiagnosticSettingsInput {
    pub expected_revision: i64,
    pub default_api_key_id: Option<i64>,
}

#[derive(Debug, Error)]
pub enum ModelDiagnosticsAdminError {
    #[error("diagnostic settings operation is forbidden")]
    PermissionDenied,
    #[error("diagnostic settings revision {revision} saved; read current settings")]
    SavedSettings { revision: i64 },
    #[error("the selected diagnostic consumer API key is unavailable")]
    ApiKeyUnavailable(DiagnosticApiKeyAvailability),
    #[error("diagnostic settings revision changed before commit")]
    RevisionConflict {
        expected_revision: i64,
        actual_revision: i64,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("diagnostic settings mutation task failed")]
    Internal,
}

#[derive(Clone)]
pub struct ModelDiagnosticsAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    operation_audit: Arc<OperationAuditService>,
}

impl ModelDiagnosticsAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        operation_audit: Arc<OperationAuditService>,
    ) -> Self {
        Self {
            mutation_runner,
            operation_audit,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn get_settings(&self) -> Result<DiagnosticSettingsView, ModelDiagnosticsAdminError> {
        let settings = DiagnosticSettingsRepository::get(&self.mutation_runner.database())
            .await
            .map_err(map_repository_error)?;
        self.project_settings(settings).await
    }

    #[cfg(test)]
    pub async fn update_settings(
        &self,
        input: UpdateDiagnosticSettingsInput,
    ) -> Result<DiagnosticSettingsView, ModelDiagnosticsAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.update_settings_owned(None, input).await })
            .await
            .map_err(|_| ModelDiagnosticsAdminError::Internal)?
    }

    pub(crate) async fn update_settings_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: UpdateDiagnosticSettingsInput,
    ) -> Result<DiagnosticSettingsView, ModelDiagnosticsAdminError> {
        if actor.permission() != UserOperation::DiagnosticsSettingsWrite {
            return Err(ModelDiagnosticsAdminError::PermissionDenied);
        }
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(
            async move { service.update_settings_owned(Some(actor), input).await },
        )
        .await
        .map_err(|_| ModelDiagnosticsAdminError::Internal)?
    }

    async fn update_settings_owned(
        &self,
        actor: Option<VerifiedOperationActor>,
        input: UpdateDiagnosticSettingsInput,
    ) -> Result<DiagnosticSettingsView, ModelDiagnosticsAdminError> {
        if input.expected_revision < 0 || input.default_api_key_id.is_some_and(|id| id <= 0) {
            return Err(PersistenceError::ParamInvalid(Some(
                "diagnostic settings input is invalid".to_string(),
            ))
            .into());
        }
        if let Some(api_key_id) = input.default_api_key_id {
            let availability = match load_api_key(&self.mutation_runner.database(), api_key_id)
                .await
            {
                Ok(api_key) => api_key_availability(&api_key, Utc::now().timestamp_millis()),
                Err(error) => {
                    if let Some(actor) = actor.as_ref() {
                        let reason =
                            if matches!(error, ModelDiagnosticsAdminError::ApiKeyUnavailable(_)) {
                                FailureReason::NotFound
                            } else {
                                FailureReason::DatabaseFailure
                            };
                        self.record_result(
                            actor,
                            SingleOutcome::Failed(reason),
                            Utc::now().timestamp_millis(),
                        )
                        .await;
                    }
                    return Err(error);
                }
            };
            if availability != DiagnosticApiKeyAvailability::Available {
                if let Some(actor) = actor.as_ref() {
                    self.record_result(
                        actor,
                        SingleOutcome::Failed(FailureReason::BusinessRejected),
                        Utc::now().timestamp_millis(),
                    )
                    .await;
                }
                return Err(ModelDiagnosticsAdminError::ApiKeyUnavailable(availability));
            }
        }
        let now = Utc::now().timestamp_millis();
        let (previous, settings) = match DiagnosticSettingsRepository::update_with_previous(
            &self.mutation_runner.database(),
            input.expected_revision,
            input.default_api_key_id,
            now,
        )
        .await
        {
            Ok(settings) => settings,
            Err(error) => {
                if let Some(actor) = actor.as_ref() {
                    let outcome = match &error {
                        DiagnosticSettingsRepositoryError::RevisionConflict { .. } => {
                            SingleOutcome::Failed(FailureReason::Conflict)
                        }
                        DiagnosticSettingsRepositoryError::Persistence(
                            PersistenceError::ParamInvalid(_),
                        ) => SingleOutcome::Failed(FailureReason::BusinessRejected),
                        DiagnosticSettingsRepositoryError::Persistence(_) => {
                            SingleOutcome::Unknown {
                                reason: UnknownReason::CommitUnconfirmed,
                                known_changes: None,
                            }
                        }
                    };
                    self.record_result(actor, outcome, Utc::now().timestamp_millis())
                        .await;
                }
                return Err(map_repository_error(error));
            }
        };
        if previous == settings {
            return self.project_settings(settings).await;
        }
        let revision = settings.revision;
        // Every diagnostic resolves this authoritative singleton afresh; no
        // cache publication is claimed or required for its selected identity.
        let mut fields = vec![AdminMutationEventField::new("revision", settings.revision)];
        fields.extend(AdminMutationEventField::optional(
            "default_api_key_id",
            settings.default_api_key_id,
        ));
        let _ = self
            .mutation_runner
            .execute(
                &[AdminMutationEffect::event(AdminMutationEvent::with_fields(
                    "manager.model_diagnostic_settings_updated",
                    fields,
                ))],
            )
            .await;
        let before = previous.default_api_key_id;
        let after = settings.default_api_key_id;
        let result = self
            .project_settings(settings)
            .await
            .map_err(|_| ModelDiagnosticsAdminError::SavedSettings { revision });
        if let Some(actor) = actor.as_ref() {
            let database = self.mutation_runner.database();
            self.operation_audit
                .record_result(|| {
                    RecordContext {
                        id: EntityId::new(database.id_generator().generate_id())?,
                        occurred_at: Utc::now().timestamp_millis(),
                        actor_user_id: EntityId::new(actor.actor().user_id())?,
                        operation_kind: OperationKind::DiagnosticSettingsUpdate,
                        target: RecordTarget {
                            kind: TargetKind::DiagnosticSettings,
                            id: None,
                        },
                    }
                    .finish(SingleOutcome::Applied {
                        changes: Changes {
                            fields: vec![FieldChange::DiagnosticConsumerKey(ValueChange {
                                before: before.map(EntityId::new).transpose()?,
                                after: after.map(EntityId::new).transpose()?,
                            })],
                            ..Default::default()
                        },
                        post_commit_failure: result
                            .as_ref()
                            .err()
                            .map(|_| PostCommitFailure::ResultReadFailed),
                    })
                })
                .await;
        }
        result
    }

    async fn record_result(
        &self,
        actor: &VerifiedOperationActor,
        outcome: SingleOutcome,
        occurred_at: i64,
    ) {
        let database = self.mutation_runner.database();
        self.operation_audit
            .record_result(|| {
                RecordContext {
                    id: EntityId::new(database.id_generator().generate_id())?,
                    occurred_at,
                    actor_user_id: EntityId::new(actor.actor().user_id())?,
                    operation_kind: OperationKind::DiagnosticSettingsUpdate,
                    target: RecordTarget {
                        kind: TargetKind::DiagnosticSettings,
                        id: None,
                    },
                }
                .finish(outcome)
            })
            .await;
    }

    async fn project_settings(
        &self,
        settings: DiagnosticSettings,
    ) -> Result<DiagnosticSettingsView, ModelDiagnosticsAdminError> {
        let Some(api_key_id) = settings.default_api_key_id else {
            return Ok(DiagnosticSettingsView {
                default_api_key_id: None,
                default_api_key: None,
                availability: DiagnosticApiKeyAvailability::Unconfigured,
                revision: settings.revision,
                updated_at: settings.updated_at,
            });
        };
        let api_key =
            match ApiKeyRepository::get_by_id(&self.mutation_runner.database(), api_key_id).await {
                Ok(api_key) => Some(api_key),
                Err(PersistenceError::DatabaseFatal(Some(message)))
                    if message.contains("Record not found") =>
                {
                    None
                }
                Err(error) => return Err(error.into()),
            };
        let availability = api_key
            .as_ref()
            .map_or(DiagnosticApiKeyAvailability::Missing, |api_key| {
                api_key_availability(api_key, Utc::now().timestamp_millis())
            });
        Ok(DiagnosticSettingsView {
            default_api_key_id: Some(api_key_id),
            default_api_key: api_key.map(|api_key| DiagnosticApiKeyReference {
                id: api_key.id,
                revision: api_key.revision,
                name: api_key.name,
                key_mask: api_key.key_mask,
            }),
            availability,
            revision: settings.revision,
            updated_at: settings.updated_at,
        })
    }
}

#[cfg(test)]
#[path = "model_diagnostics_audit_tests.rs"]
mod audit_tests;

fn map_repository_error(error: DiagnosticSettingsRepositoryError) -> ModelDiagnosticsAdminError {
    match error {
        DiagnosticSettingsRepositoryError::RevisionConflict {
            expected_revision,
            actual_revision,
        } => ModelDiagnosticsAdminError::RevisionConflict {
            expected_revision,
            actual_revision,
        },
        DiagnosticSettingsRepositoryError::Persistence(error) => error.into(),
    }
}

async fn load_api_key(
    database: &cyder_database::runtime::DatabaseRuntime,
    api_key_id: i64,
) -> Result<ApiKey, ModelDiagnosticsAdminError> {
    if api_key_id <= 0 {
        return Err(PersistenceError::ParamInvalid(Some(
            "default_api_key_id must be positive".to_string(),
        ))
        .into());
    }
    match ApiKeyRepository::get_by_id(database, api_key_id).await {
        Ok(api_key) => Ok(api_key),
        Err(PersistenceError::DatabaseFatal(Some(message)))
            if message.contains("Record not found") =>
        {
            Err(ModelDiagnosticsAdminError::ApiKeyUnavailable(
                DiagnosticApiKeyAvailability::Missing,
            ))
        }
        Err(error) => Err(error.into()),
    }
}

fn api_key_availability(api_key: &ApiKey, now_ms: i64) -> DiagnosticApiKeyAvailability {
    match classify_api_key_authentication(api_key, now_ms) {
        ApiKeyAuthenticationState::Active => DiagnosticApiKeyAvailability::Available,
        ApiKeyAuthenticationState::Disabled { .. } => DiagnosticApiKeyAvailability::Disabled,
        ApiKeyAuthenticationState::Expired { .. } => DiagnosticApiKeyAvailability::Expired,
        ApiKeyAuthenticationState::InvalidOrDeleted => DiagnosticApiKeyAvailability::Missing,
    }
}

#[cfg(test)]
mod tests {
    use cyder_database::TestDatabase;
    use cyder_domain::credit::AccountCurrency;

    use crate::service::{
        app_state::create_test_app_state,
        model_diagnostics::{
            DiagnosticConsumerIdentityError, DiagnosticConsumerIdentityResolver,
            DiagnosticConsumerIdentityUnavailable,
        },
    };

    use super::*;

    #[tokio::test]
    async fn settings_and_identity_resolver_recheck_current_api_key_state() {
        let database = TestDatabase::new_sqlite_default("model-diagnostic-admin.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let initial = app_state
            .admin()
            .model_diagnostics
            .get_settings()
            .await
            .unwrap();
        assert_eq!(
            initial.availability,
            DiagnosticApiKeyAvailability::Unconfigured
        );
        assert_eq!(
            app_state
                .model_diagnostics()
                .resolve(Utc::now().timestamp_millis())
                .await
                .unwrap_err()
                .to_string(),
            DiagnosticConsumerIdentityUnavailable::NotConfigured.to_string()
        );

        assert!(matches!(
            app_state
                .admin()
                .model_diagnostics
                .update_settings(UpdateDiagnosticSettingsInput {
                    expected_revision: initial.revision,
                    default_api_key_id: Some(999_999),
                })
                .await,
            Err(ModelDiagnosticsAdminError::ApiKeyUnavailable(
                DiagnosticApiKeyAvailability::Missing
            ))
        ));

        let owner = app_state
            .auth()
            .create_user(crate::service::auth::CreateLoginUser {
                username: "diagnostic_owner".into(),
                nickname: "Diagnostic owner".into(),
                currency: Some(AccountCurrency::Usd),
                opening_balance_micros: 0,
            })
            .await
            .unwrap();
        let created = app_state
            .admin()
            .user
            .issue_key(
                owner.user_id,
                crate::service::admin::user::CreateUserKeyRequest {
                    name: "diagnostic consumer".into(),
                    description: Some("formal model diagnostics".into()),
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        app_state
            .admin()
            .model_diagnostics
            .mutation_runner()
            .drain_mutation_events();
        let selected = app_state
            .admin()
            .model_diagnostics
            .update_settings(UpdateDiagnosticSettingsInput {
                expected_revision: initial.revision,
                default_api_key_id: Some(created.key.id),
            })
            .await
            .unwrap();
        assert_eq!(
            selected.availability,
            DiagnosticApiKeyAvailability::Available
        );
        let reference = selected.default_api_key.as_ref().unwrap();
        assert_eq!(reference.name, "diagnostic consumer");
        assert_eq!(reference.key_mask, created.key.key_mask);
        assert_eq!(reference.revision, created.key.revision);
        let serialized = serde_json::to_string(&selected).unwrap();
        assert!(!serialized.contains(&created.api_key));
        assert!(!serialized.contains("api_key_hash"));
        let events = app_state
            .admin()
            .model_diagnostics
            .mutation_runner()
            .drain_mutation_events();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_name(),
            "manager.model_diagnostic_settings_updated"
        );
        assert!(
            events[0]
                .fields()
                .iter()
                .any(|field| field.key() == "default_api_key_id"
                    && field.value() == created.key.id.to_string())
        );

        let identity = app_state
            .model_diagnostics()
            .resolve(Utc::now().timestamp_millis())
            .await
            .unwrap();
        assert_eq!(identity.api_key.id, created.key.id);
        assert!(matches!(
            app_state
                .admin()
                .model_diagnostics
                .update_settings(UpdateDiagnosticSettingsInput {
                    expected_revision: initial.revision,
                    default_api_key_id: None,
                })
                .await,
            Err(ModelDiagnosticsAdminError::RevisionConflict {
                expected_revision: 0,
                actual_revision: 1,
            })
        ));

        app_state
            .admin()
            .user
            .update_key(
                owner.user_id,
                created.key.id,
                crate::service::admin::user::UpdateUserKeyRequest {
                    expected_revision: created.key.revision,
                    name: created.key.name.clone(),
                    description: created.key.description.clone(),
                    is_enabled: false,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        let current = app_state
            .admin()
            .model_diagnostics
            .get_settings()
            .await
            .unwrap();
        assert_eq!(current.availability, DiagnosticApiKeyAvailability::Disabled);
        assert!(matches!(
            app_state
                .model_diagnostics()
                .resolve(Utc::now().timestamp_millis())
                .await,
            Err(DiagnosticConsumerIdentityError::Unavailable(
                DiagnosticConsumerIdentityUnavailable::Disabled
            ))
        ));
    }
}
