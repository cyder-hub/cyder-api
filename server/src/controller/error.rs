use axum::{
    Json,
    response::{IntoResponse, Response},
};
use reqwest::StatusCode;
use serde_json::json;

#[derive(Debug)]
pub enum ManagerApiError {
    ParamInvalid(Option<String>),
    DatabaseFatal(Option<String>),
    DatabaseDup(Option<String>),
    NotFound(Option<String>),
    ApiKeySecretUnavailable,
    ProviderApiKeySecretUnavailable,
    ProviderRuntimeRefreshFailed,
    FactQueryBusy,
    ProviderBalanceUnavailable,
    LogicalPublicNameConflict {
        public_name: String,
        owners: Vec<cyder_database::logical_public_name::LogicalPublicNameConflictOwner>,
    },
    LogicalModelRevisionConflict {
        logical_model_id: i64,
        expected_revision: i64,
        actual_revision: i64,
    },
    ProviderCredentialRevisionConflict {
        provider_id: i64,
        credential_id: i64,
        expected_revision: i64,
        actual_revision: i64,
    },
    ProviderRevisionConflict {
        provider_id: i64,
        expected_revision: i64,
    },
    LogicalModelTargetInUse {
        resource_type: &'static str,
        resource_id: i64,
        references: Vec<ManagerLogicalModelTargetReference>,
    },
    PublicNameStateConflict {
        root: cyder_domain::logical_model::LogicalPublicNameImpactRoot,
    },
    PublicNamePreviewRequired {
        operation: &'static str,
        root_type: &'static str,
        root_id: i64,
    },
    ModelsCatalogUnavailable,
    ModelAvailabilityInvariant,
    DiagnosticSettingsRevisionConflict {
        expected_revision: i64,
        actual_revision: i64,
    },
    DiagnosticSettingsSaved {
        revision: i64,
    },
    DiagnosticApiKeyUnavailable {
        availability: crate::service::admin::model_diagnostics::DiagnosticApiKeyAvailability,
    },
    DiagnosticPlanStale,
    DiagnosticCredentialInvalid {
        reason: String,
    },
    DiagnosticBusy,
    PricingScheduleReferenced(Vec<cyder_database::pricing_schedule::ReferencingRateCardVersion>),
    PricingScheduleRevisionConflict,
    PriceSimulationContextConflict,
    PriceSimulationUnavailable,
    PriceSimulationTooLarge,
    ModelDiscoveryBusy,
    ModelDiscoveryUnavailable,
    ModelDiscoveryTooLarge,
    ModelImportTooLarge,
    ModelBatchTooLarge,
    RuntimeSyncFailed(ManagerRuntimeSyncResource),
    UserSavedResultUnavailable {
        user_id: i64,
        revision: i64,
    },
    UserCommandSavedResultUnavailable {
        user_id: i64,
        resource: crate::service::admin::user::UserSavedResource,
        id: Option<i64>,
        revision: i64,
    },
    UserGroupRevisionConflict,
    UserGroupNameConflict,
    UserDefaultGroupRevisionConflict,
    UserModelAccessUnavailable,
    UserKeyPolicyRevisionConflict,
    UserKeyLimitExceeded {
        active_key_roots: i64,
        max_keys_per_user: i32,
    },
    Unauthorized(Option<String>),
    Forbidden(Option<String>),
    StoreError(Option<String>), // For AppStoreError
    InternalServerError(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ManagerLogicalModelTargetReference {
    pub logical_model_id: i64,
    pub target_model_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRuntimeSyncResource {
    LogicalModel {
        id: i64,
        revision: i64,
    },
    ApiKeySnapshot {
        id: i64,
        updated_at: i64,
    },
    Model {
        receipt: crate::service::admin::model::ModelAdminCommitReceipt,
    },
    Provider {
        receipt: crate::service::admin::provider::ProviderAdminCommitReceipt,
    },
    RequestPatch {
        receipt: crate::service::admin::request_patch::RequestPatchAdminCommitReceipt,
    },
    PricingSchedule {
        id: i64,
    },
    UserGroupAccess,
}

impl From<crate::service::app_state::AppStoreError> for ManagerApiError {
    fn from(err: crate::service::app_state::AppStoreError) -> Self {
        ManagerApiError::StoreError(Some(err.to_string()))
    }
}

#[cfg(test)]
impl From<crate::service::admin::auth::AccessCredentialError> for ManagerApiError {
    fn from(error: crate::service::admin::auth::AccessCredentialError) -> Self {
        use crate::service::admin::auth::AccessCredentialError;

        match error {
            AccessCredentialError::EpochMismatchOrUninitialized
            | AccessCredentialError::SessionInvalid => Self::Unauthorized(None),
            AccessCredentialError::Unavailable | AccessCredentialError::SessionUnavailable => {
                Self::StoreError(None)
            }
        }
    }
}

impl From<cyder_database::error::PersistenceError> for ManagerApiError {
    fn from(error: cyder_database::error::PersistenceError) -> Self {
        use cyder_database::error::PersistenceError;

        match error {
            PersistenceError::ParamInvalid(message) => Self::ParamInvalid(message),
            PersistenceError::DatabaseFatal(message) => Self::DatabaseFatal(message),
            PersistenceError::DatabaseDup(message) => Self::DatabaseDup(message),
            PersistenceError::NotFound(message) => Self::NotFound(message),
            PersistenceError::ApiKeySecretUnavailable => Self::ApiKeySecretUnavailable,
            PersistenceError::InternalServerError(message) => Self::InternalServerError(message),
            runtime_error => Self::DatabaseFatal(Some(runtime_error.to_string())),
        }
    }
}

impl From<cyder_database::user_key_policy::UserKeyPolicyRepositoryError> for ManagerApiError {
    fn from(error: cyder_database::user_key_policy::UserKeyPolicyRepositoryError) -> Self {
        use cyder_database::user_key_policy::UserKeyPolicyRepositoryError;
        match error {
            UserKeyPolicyRepositoryError::Invalid(error) => {
                Self::ParamInvalid(Some(error.to_string()))
            }
            UserKeyPolicyRepositoryError::RevisionConflict => Self::UserKeyPolicyRevisionConflict,
            UserKeyPolicyRepositoryError::Inconsistent => {
                Self::DatabaseFatal(Some("User Key policy is inconsistent".into()))
            }
            UserKeyPolicyRepositoryError::Database(error) => {
                Self::DatabaseFatal(Some(error.to_string()))
            }
            UserKeyPolicyRepositoryError::Runtime(error) => error.into(),
        }
    }
}

impl From<crate::service::user_keys::UserKeyCommandError> for ManagerApiError {
    fn from(error: crate::service::user_keys::UserKeyCommandError) -> Self {
        use crate::service::user_keys::UserKeyCommandError;
        match error {
            UserKeyCommandError::Audit(_) => {
                Self::StoreError(Some("operation evidence unavailable".into()))
            }
            UserKeyCommandError::Policy(error) => error.into(),
            UserKeyCommandError::Repository(error) => Self::from(
                crate::service::admin::user::UserAdminError::Repository(error),
            ),
            UserKeyCommandError::Persistence(error) => error.into(),
            UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                revision,
                ..
            } => Self::UserCommandSavedResultUnavailable {
                user_id,
                resource: crate::service::admin::user::UserSavedResource::Key,
                id: Some(key_id),
                revision,
            },
        }
    }
}

impl From<crate::service::admin::user_group::UserGroupAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::user_group::UserGroupAdminError) -> Self {
        use crate::service::admin::user_group::UserGroupAdminError;
        use crate::service::user_model_access::UserModelAccessError;
        use cyder_database::user_group::UserGroupRepositoryError;

        match error {
            UserGroupAdminError::AuditUnavailable(_) => Self::StoreError(None),
            UserGroupAdminError::Repository(error) => match error {
                UserGroupRepositoryError::InvalidGroup(error) => {
                    Self::ParamInvalid(Some(error.to_string()))
                }
                UserGroupRepositoryError::NameConflict => Self::UserGroupNameConflict,
                UserGroupRepositoryError::GroupNotFound(_)
                | UserGroupRepositoryError::UserNotFound(_) => Self::NotFound(None),
                UserGroupRepositoryError::TargetNotFound(target) => {
                    Self::ParamInvalid(Some(format!("model target {target:?} was not found")))
                }
                UserGroupRepositoryError::GroupRevisionConflict => Self::UserGroupRevisionConflict,
                UserGroupRepositoryError::DefaultRevisionConflict => {
                    Self::UserDefaultGroupRevisionConflict
                }
                UserGroupRepositoryError::InvalidDefaultGroup => {
                    Self::ParamInvalid(Some("default group must be enabled and not deleted".into()))
                }
                UserGroupRepositoryError::Inconsistent => {
                    Self::DatabaseFatal(Some("group persistence state is inconsistent".into()))
                }
                UserGroupRepositoryError::Database(error) => {
                    Self::DatabaseFatal(Some(error.to_string()))
                }
                UserGroupRepositoryError::Runtime(error) => error.into(),
            },
            UserGroupAdminError::Access(UserModelAccessError::CommittedButUnpublished) => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::UserGroupAccess)
            }
            UserGroupAdminError::Access(
                UserModelAccessError::Unavailable(_) | UserModelAccessError::OwnerUnavailable,
            ) => Self::UserModelAccessUnavailable,
            UserGroupAdminError::Access(UserModelAccessError::OwnerLookup(_)) => {
                Self::UserModelAccessUnavailable
            }
            UserGroupAdminError::Access(UserModelAccessError::Repository(error)) => {
                Self::DatabaseFatal(Some(error.to_string()))
            }
            UserGroupAdminError::OutcomeUnknown => Self::UserModelAccessUnavailable,
        }
    }
}

#[cfg(test)]
impl From<crate::service::admin::api_key::ApiKeyAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::api_key::ApiKeyAdminError) -> Self {
        use crate::service::admin::api_key::ApiKeyAdminError;

        match error {
            ApiKeyAdminError::Persistence(error) => error.into(),
            ApiKeyAdminError::CreditRuntime(message) => Self::StoreError(message),
            ApiKeyAdminError::SecretUnavailable => Self::ApiKeySecretUnavailable,
            ApiKeyAdminError::InvalidSecret(message) => Self::ParamInvalid(message),
            ApiKeyAdminError::Internal(message) => Self::InternalServerError(message),
            ApiKeyAdminError::RuntimeSync { id, updated_at, .. } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::ApiKeySnapshot {
                    id,
                    updated_at,
                })
            }
        }
    }
}

impl From<crate::service::admin::user::UserAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::user::UserAdminError) -> Self {
        #[cfg(test)]
        use crate::service::admin::credit_account::{
            CreditAccountAdminError, CreditAccountAdminFailure,
        };
        use crate::service::admin::user::UserAdminError;
        use crate::service::runtime::user_governance::UserPolicyUpdateError;
        use cyder_database::user::UserRepositoryError;
        fn repository(error: UserRepositoryError) -> ManagerApiError {
            match error {
                UserRepositoryError::Plan(error) => plan(error),
                UserRepositoryError::InvalidUser(error) => {
                    ManagerApiError::ParamInvalid(Some(error.to_string()))
                }
                UserRepositoryError::InvalidAmount(error) => {
                    ManagerApiError::ParamInvalid(Some(error.to_string()))
                }
                UserRepositoryError::InvalidLedger(error) => {
                    ManagerApiError::ParamInvalid(Some(error.to_string()))
                }
                UserRepositoryError::AdjustmentConflict => ManagerApiError::DatabaseDup(Some(
                    "wallet operation conflicts with current state".into(),
                )),
                UserRepositoryError::InvalidKey(message)
                | UserRepositoryError::InvalidSearch(message) => {
                    ManagerApiError::ParamInvalid(Some(message))
                }
                UserRepositoryError::UsernameConflict => {
                    ManagerApiError::DatabaseDup(Some("username already exists".into()))
                }
                UserRepositoryError::KeyConflict => ManagerApiError::DatabaseDup(Some(
                    "Key name or credential already exists".into(),
                )),
                UserRepositoryError::KeyLimitExceeded {
                    active_key_roots,
                    max_keys_per_user,
                } => ManagerApiError::UserKeyLimitExceeded {
                    active_key_roots,
                    max_keys_per_user,
                },
                UserRepositoryError::RevisionConflict => {
                    ManagerApiError::DatabaseDup(Some("User or Key revision changed".into()))
                }
                UserRepositoryError::Admission(error) => {
                    use cyder_database::user_admission_policy::UserAdmissionPolicyRepositoryError as E;
                    match error {
                        E::RevisionConflict => ManagerApiError::DatabaseDup(Some(
                            "User admission policy revision changed".into(),
                        )),
                        E::Invalid(error) => ManagerApiError::ParamInvalid(Some(error.to_string())),
                        E::Inconsistent(id) => ManagerApiError::DatabaseFatal(Some(format!(
                            "User {id} admission policy is inconsistent"
                        ))),
                        E::Database(error) => {
                            ManagerApiError::DatabaseFatal(Some(error.to_string()))
                        }
                        E::Runtime(error) => error.into(),
                    }
                }
                UserRepositoryError::NotFound(id) => ManagerApiError::NotFound(Some(format!(
                    "User or Key {id} was not found in this context"
                ))),
                UserRepositoryError::Inconsistent => {
                    ManagerApiError::DatabaseFatal(Some("User aggregate is inconsistent".into()))
                }
                UserRepositoryError::Database(error) => {
                    ManagerApiError::DatabaseFatal(Some(error.to_string()))
                }
                UserRepositoryError::Runtime(error) => error.into(),
            }
        }
        fn plan(
            error: cyder_database::credit_replenishment::v2::PlanRepositoryErrorV2,
        ) -> ManagerApiError {
            use cyder_database::credit_replenishment::v2::PlanRepositoryErrorV2 as E;
            use cyder_domain::credit::v2::CreditErrorV2 as D;
            match error {
                E::UserNotFound(id) | E::PlanNotFound(id) => {
                    ManagerApiError::NotFound(Some(format!("User or plan {id} was not found")))
                }
                E::Domain(D::Conflict) => {
                    ManagerApiError::DatabaseDup(Some("plan configuration revision changed".into()))
                }
                E::Domain(D::Overflow) => {
                    ManagerApiError::ParamInvalid(Some("plan amount or revision overflows".into()))
                }
                E::Domain(D::Integrity(_)) | E::Database(_) => {
                    ManagerApiError::DatabaseFatal(Some("plan aggregate is inconsistent".into()))
                }
                E::Persistence(error) => error.into(),
                E::Domain(error) => ManagerApiError::ParamInvalid(Some(error.to_string())),
            }
        }
        #[cfg(test)]
        fn replenishment(
            error: cyder_database::credit_replenishment::CreditReplenishmentRepositoryError,
        ) -> ManagerApiError {
            match CreditAccountAdminError::Replenishment(error).failure() {
                CreditAccountAdminFailure::Validation(message) => {
                    ManagerApiError::ParamInvalid(Some(message))
                }
                CreditAccountAdminFailure::CursorNotFound => {
                    ManagerApiError::NotFound(Some("plan cursor was not found".into()))
                }
                CreditAccountAdminFailure::Conflict(message) => {
                    ManagerApiError::DatabaseDup(Some(message))
                }
                CreditAccountAdminFailure::NotFound(message) => {
                    ManagerApiError::NotFound(Some(message))
                }
                CreditAccountAdminFailure::Unavailable => {
                    ManagerApiError::StoreError(Some("plan runtime unavailable".into()))
                }
                CreditAccountAdminFailure::Internal => {
                    ManagerApiError::DatabaseFatal(Some("plan aggregate is inconsistent".into()))
                }
            }
        }
        match error {
            UserAdminError::AuditUnavailable(_) => Self::StoreError(None),
            UserAdminError::SavedUser { user_id, revision } => {
                Self::UserSavedResultUnavailable { user_id, revision }
            }
            UserAdminError::SavedCommand {
                user_id,
                resource,
                id,
                revision,
            } => Self::UserCommandSavedResultUnavailable {
                user_id,
                resource,
                id,
                revision,
            },
            #[cfg(not(test))]
            UserAdminError::Credential(error) => {
                use crate::service::auth::CredentialMutationError;
                match error {
                    CredentialMutationError::AuditUnavailable(_) => Self::StoreError(None),
                    CredentialMutationError::InvalidInput => {
                        Self::ParamInvalid(Some("invalid User creation input".into()))
                    }
                    CredentialMutationError::Repository(
                        cyder_database::user_auth::UserAuthRepositoryError::UsernameConflict,
                    ) => Self::DatabaseDup(Some("username already exists".into())),
                    CredentialMutationError::Repository(
                        cyder_database::user_auth::UserAuthRepositoryError::CredentialRevisionConflict
                        | cyder_database::user_auth::UserAuthRepositoryError::UserRevisionConflict,
                    ) => Self::DatabaseDup(Some("User credential revision changed".into())),
                    CredentialMutationError::Repository(
                        cyder_database::user_auth::UserAuthRepositoryError::AdministratorTarget,
                    ) => Self::Forbidden(Some("administrator password reset is not permitted".into())),
                    CredentialMutationError::Repository(
                        cyder_database::user_auth::UserAuthRepositoryError::NotFound(_),
                    ) => Self::NotFound(Some("User was not found".into())),
                    CredentialMutationError::Repository(_) => {
                        Self::DatabaseFatal(Some("User credential mutation failed".into()))
                    }
                    CredentialMutationError::Busy => {
                        Self::StoreError(Some("password hashing is busy".into()))
                    }
                    CredentialMutationError::CommittedButUnpublished { user_id } => Self::UserSavedResultUnavailable { user_id, revision: 0 },
                    CredentialMutationError::OutcomeUnknown { .. }
                    | CredentialMutationError::Unavailable => Self::StoreError(Some(
                        "credential mutation outcome requires inspection".into(),
                    )),
                }
            }
            #[cfg(not(test))]
            UserAdminError::AuthRepository(error) => {
                use cyder_database::user_auth::UserAuthRepositoryError;
                match error {
                    UserAuthRepositoryError::CredentialRevisionConflict
                    | UserAuthRepositoryError::UserRevisionConflict
                    | UserAuthRepositoryError::SessionConflict
                    | UserAuthRepositoryError::UsernameConflict => {
                        Self::DatabaseDup(Some("User credential state changed".into()))
                    }
                    UserAuthRepositoryError::AdministratorTarget => {
                        Self::Forbidden(Some("administrator target is not permitted".into()))
                    }
                    UserAuthRepositoryError::NotFound(_) => {
                        Self::NotFound(Some("User was not found".into()))
                    }
                    _ => Self::DatabaseFatal(Some("User credential query failed".into())),
                }
            }
            UserAdminError::Repository(error) => repository(error),
            UserAdminError::Persistence(error) => error.into(),
            UserAdminError::Plan(error) => plan(error),
            #[cfg(test)]
            UserAdminError::Replenishment(error) => replenishment(error),
            UserAdminError::Policy(UserPolicyUpdateError::Repository(error)) => repository(error),
            #[cfg(test)]
            UserAdminError::Policy(UserPolicyUpdateError::Replenishment(error)) => {
                replenishment(error)
            }
            UserAdminError::Policy(UserPolicyUpdateError::CommittedButUnpublished {
                user_id,
                revision,
                cause,
            }) => Self::StoreError(Some(format!(
                "User {user_id} revision {revision} committed without runtime policy: {cause}"
            ))),
            UserAdminError::Money(error) => Self::DatabaseFatal(Some(error.to_string())),
            UserAdminError::InvalidInput(message) => Self::ParamInvalid(Some(message)),
            UserAdminError::MutationTask => {
                Self::StoreError(Some("User mutation task failed".into()))
            }
            UserAdminError::CommittedButUnpublished { user_id, cause } => Self::StoreError(Some(
                format!("User {user_id} committed without runtime policy: {cause}"),
            )),
            UserAdminError::SecretProtection => {
                Self::InternalServerError(Some("API Key secret protection failed".into()))
            }
            UserAdminError::SecretUnavailable => Self::ApiKeySecretUnavailable,
            UserAdminError::KeyPolicy(error) => error.into(),
        }
    }
}

impl From<crate::service::admin::model_diagnostics::ModelDiagnosticsAdminError>
    for ManagerApiError
{
    fn from(error: crate::service::admin::model_diagnostics::ModelDiagnosticsAdminError) -> Self {
        use crate::service::admin::model_diagnostics::ModelDiagnosticsAdminError;
        match error {
            ModelDiagnosticsAdminError::AuditUnavailable(_) => Self::StoreError(None),
            ModelDiagnosticsAdminError::SavedSettings { revision } => {
                Self::DiagnosticSettingsSaved { revision }
            }
            ModelDiagnosticsAdminError::ApiKeyUnavailable(availability) => {
                Self::DiagnosticApiKeyUnavailable { availability }
            }
            ModelDiagnosticsAdminError::RevisionConflict {
                expected_revision,
                actual_revision,
            } => Self::DiagnosticSettingsRevisionConflict {
                expected_revision,
                actual_revision,
            },
            ModelDiagnosticsAdminError::Persistence(error) => error.into(),
            ModelDiagnosticsAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::rate_card::RateCardAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::rate_card::RateCardAdminError) -> Self {
        use crate::service::admin::rate_card::RateCardAdminError;

        match error {
            RateCardAdminError::AuditUnavailable(_) => Self::StoreError(None),
            RateCardAdminError::InvalidInput(message) => Self::ParamInvalid(message),
            RateCardAdminError::NotFound(message) => Self::NotFound(message),
            RateCardAdminError::Contract(error) => Self::ParamInvalid(Some(error.to_string())),
            RateCardAdminError::ContractV5(error) => Self::ParamInvalid(Some(error.to_string())),
            RateCardAdminError::Lifecycle(error) => Self::ParamInvalid(Some(error.to_string())),
            RateCardAdminError::ScheduleCatalog(error) => Self::StoreError(Some(error.to_string())),
            RateCardAdminError::Internal(error) => Self::StoreError(Some(error)),
            RateCardAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::Persistence(error),
            ) => error.into(),
            RateCardAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::Inconsistent,
            ) => Self::StoreError(Some("Rate Card catalog graph is inconsistent".into())),
            RateCardAdminError::Persistence(error) => Self::ParamInvalid(Some(error.to_string())),
        }
    }
}

impl From<crate::service::admin::pricing_schedule::PricingScheduleAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::pricing_schedule::PricingScheduleAdminError) -> Self {
        use crate::service::admin::pricing_schedule::PricingScheduleAdminError;
        use cyder_database::pricing_schedule::PricingSchedulePersistenceError;
        match error {
            PricingScheduleAdminError::AuditUnavailable(_) => Self::StoreError(None),
            PricingScheduleAdminError::Contract(
                cyder_domain::cost::pricing_schedule::PricingScheduleError::RevisionConflict,
            ) => Self::PricingScheduleRevisionConflict,
            PricingScheduleAdminError::Contract(error) => {
                Self::ParamInvalid(Some(error.to_string()))
            }
            PricingScheduleAdminError::InvalidInput(message) => Self::ParamInvalid(Some(message)),
            PricingScheduleAdminError::Persistence(
                PricingSchedulePersistenceError::RevisionConflict,
            ) => Self::PricingScheduleRevisionConflict,
            PricingScheduleAdminError::Persistence(PricingSchedulePersistenceError::Referenced) => {
                Self::DatabaseDup(Some("pricing schedule is referenced".into()))
            }
            PricingScheduleAdminError::Persistence(
                PricingSchedulePersistenceError::Inconsistent,
            ) => Self::ParamInvalid(Some("pricing schedule graph is invalid".into())),
            PricingScheduleAdminError::Persistence(
                PricingSchedulePersistenceError::Persistence(
                    cyder_database::error::PersistenceError::DatabaseFatal(Some(message)),
                ),
            ) if message == "Record not found" => {
                Self::NotFound(Some("pricing schedule was not found".into()))
            }
            PricingScheduleAdminError::Persistence(
                PricingSchedulePersistenceError::Persistence(error),
            ) => error.into(),
            PricingScheduleAdminError::Referenced(references) => {
                Self::PricingScheduleReferenced(references)
            }
            PricingScheduleAdminError::Catalog(
                crate::service::catalog::PricingScheduleCatalogError::CommittedSync {
                    schedule_id,
                    ..
                },
            ) => Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::PricingSchedule {
                id: schedule_id,
            }),
            PricingScheduleAdminError::Catalog(error) => Self::StoreError(Some(error.to_string())),
            PricingScheduleAdminError::Internal(message) => {
                Self::InternalServerError(Some(message))
            }
        }
    }
}

impl From<crate::service::admin::logical_model::LogicalModelAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::logical_model::LogicalModelAdminError) -> Self {
        use crate::service::admin::logical_model::LogicalModelAdminError;
        match error {
            LogicalModelAdminError::Contract(error) => Self::ParamInvalid(Some(error.to_string())),
            LogicalModelAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::Persistence(error),
            ) => error.into(),
            LogicalModelAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::RevisionConflict,
            ) => Self::DatabaseDup(Some(
                "Logical Model revision changed before commit".to_string(),
            )),
            LogicalModelAdminError::Persistence(error) => {
                Self::ParamInvalid(Some(error.to_string()))
            }
            LogicalModelAdminError::PublicNameRepository(error) => {
                map_public_name_repository_error(error)
            }
            LogicalModelAdminError::RevisionConflict {
                logical_model_id,
                expected_revision,
                actual_revision,
            } => Self::LogicalModelRevisionConflict {
                logical_model_id,
                expected_revision,
                actual_revision,
            },
            LogicalModelAdminError::RuntimeSync { id, revision, .. } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::LogicalModel { id, revision })
            }
            LogicalModelAdminError::Access(_) => Self::UserModelAccessUnavailable,
            LogicalModelAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

fn map_public_name_repository_error(
    error: cyder_database::logical_public_name::LogicalPublicNameRepositoryError,
) -> ManagerApiError {
    use cyder_database::logical_public_name::LogicalPublicNameRepositoryError;
    use cyder_domain::logical_model::LogicalPublicNameDiagnosticKind;

    match error {
        LogicalPublicNameRepositoryError::RegistryTransition {
            diagnostics_after,
            families_after,
            ..
        } => {
            let conflict = diagnostics_after.iter().find(|diagnostic| {
                diagnostic.key.kind == LogicalPublicNameDiagnosticKind::PublicNameConflict
            });
            let Some(conflict) = conflict else {
                return ManagerApiError::DatabaseFatal(None);
            };
            let Some(public_name) = conflict.key.public_name.clone() else {
                return ManagerApiError::DatabaseFatal(None);
            };
            let mut owners = conflict
                .key
                .logical_model_ids
                .iter()
                .filter_map(|logical_model_id| {
                    families_after
                        .iter()
                        .find(|family| family.logical_model_id == *logical_model_id)
                        .map(|family| {
                            cyder_database::logical_public_name::LogicalPublicNameConflictOwner {
                                logical_model_id: *logical_model_id,
                                base_name: family.base_name.clone(),
                            }
                        })
                })
                .collect::<Vec<_>>();
            owners.sort_by_key(|owner| owner.logical_model_id);
            ManagerApiError::LogicalPublicNameConflict {
                public_name,
                owners,
            }
        }
        error @ (LogicalPublicNameRepositoryError::UnsupportedContractVersion { .. }
        | LogicalPublicNameRepositoryError::Fingerprint(_)) => {
            ManagerApiError::ParamInvalid(Some(error.to_string()))
        }
        LogicalPublicNameRepositoryError::StateConflict { root, .. }
        | LogicalPublicNameRepositoryError::ProjectedStateConflict { root } => {
            ManagerApiError::PublicNameStateConflict { root }
        }
        LogicalPublicNameRepositoryError::NameConflict {
            public_name,
            owners,
        } => ManagerApiError::LogicalPublicNameConflict {
            public_name,
            owners,
        },
        LogicalPublicNameRepositoryError::MutationRootNotFound { logical_model_id } => {
            ManagerApiError::NotFound(Some(format!(
                "Logical Model {logical_model_id} was not found"
            )))
        }
        LogicalPublicNameRepositoryError::Database { .. } => ManagerApiError::DatabaseFatal(None),
        LogicalPublicNameRepositoryError::Persistence(error) => error.into(),
        LogicalPublicNameRepositoryError::Impact(_) => ManagerApiError::DatabaseFatal(None),
    }
}

impl From<crate::service::admin::model::ModelAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::model::ModelAdminError) -> Self {
        use crate::service::admin::model::ModelAdminError;

        match error {
            ModelAdminError::Contract(error) => Self::ParamInvalid(Some(error.to_string())),
            ModelAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::Persistence(error),
            ) => error.into(),
            ModelAdminError::Persistence(
                cyder_database::catalog_v2::CatalogV2PersistenceError::RevisionConflict,
            ) => Self::DatabaseDup(Some("Model revision changed before commit".to_string())),
            ModelAdminError::Persistence(error) => Self::ParamInvalid(Some(error.to_string())),
            ModelAdminError::Invariant(message) => Self::DatabaseFatal(message),
            ModelAdminError::RuntimeSync { receipt } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::Model { receipt })
            }
            ModelAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::provider::ProviderAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::provider::ProviderAdminError) -> Self {
        use crate::service::admin::provider::ProviderAdminError;

        match error {
            ProviderAdminError::Persistence(error) => error.into(),
            ProviderAdminError::AuditUnavailable(_) => Self::StoreError(None),
            ProviderAdminError::LogicalModelReferences {
                provider_id,
                references,
            } => Self::LogicalModelTargetInUse {
                resource_type: "PROVIDER",
                resource_id: provider_id,
                references: references
                    .into_iter()
                    .map(|reference| ManagerLogicalModelTargetReference {
                        logical_model_id: reference.logical_model_id,
                        target_model_id: reference.target_model_id,
                    })
                    .collect(),
            },
            ProviderAdminError::InvalidInput(message) => Self::ParamInvalid(message),
            ProviderAdminError::RevisionConflict {
                provider_id,
                expected_revision,
            } => Self::ProviderRevisionConflict {
                provider_id,
                expected_revision,
            },
            ProviderAdminError::CredentialRevisionConflict {
                provider_id,
                credential_id,
                expected_revision,
                actual_revision,
            } => Self::ProviderCredentialRevisionConflict {
                provider_id,
                credential_id,
                expected_revision,
                actual_revision,
            },
            ProviderAdminError::NotFound(message) => Self::NotFound(message),
            ProviderAdminError::CredentialUnavailable => Self::ProviderApiKeySecretUnavailable,
            ProviderAdminError::RuntimeRefreshFailed => Self::ProviderRuntimeRefreshFailed,
            ProviderAdminError::RuntimeSync { receipt } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::Provider { receipt })
            }
            ProviderAdminError::Invariant(message) => Self::DatabaseFatal(message),
        }
    }
}

impl From<crate::service::admin::request_patch::RequestPatchAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::request_patch::RequestPatchAdminError) -> Self {
        use crate::service::admin::request_patch::RequestPatchAdminError;

        match error {
            RequestPatchAdminError::Persistence(error) => error.into(),
            RequestPatchAdminError::Mutation(error) => match error {
                cyder_database::request_patch::RequestPatchMutationError::Persistence(error) => {
                    error.into()
                }
                cyder_database::request_patch::RequestPatchMutationError::PublicName(error) => {
                    map_public_name_repository_error(error)
                }
                cyder_database::request_patch::RequestPatchMutationError::PreviewRequired {
                    operation,
                    variant_id,
                } => Self::PublicNamePreviewRequired {
                    operation: match operation {
                        cyder_database::request_patch::RequestPatchPublicNameMutationOperation::Create => "PATCH_VARIANT_CREATE",
                        cyder_database::request_patch::RequestPatchPublicNameMutationOperation::Replace => "PATCH_VARIANT_UPDATE",
                        cyder_database::request_patch::RequestPatchPublicNameMutationOperation::Delete => "PATCH_VARIANT_DELETE",
                    },
                    root_type: "PATCH_VARIANT",
                    root_id: variant_id,
                },
            },
            RequestPatchAdminError::InvalidInput(message) => Self::ParamInvalid(message),
            RequestPatchAdminError::RuntimeSync { receipt } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::RequestPatch { receipt })
            }
            RequestPatchAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::request_record::RequestRecordReadError> for ManagerApiError {
    fn from(error: crate::service::admin::request_record::RequestRecordReadError) -> Self {
        use crate::service::admin::request_record::RequestRecordReadError;

        match error {
            RequestRecordReadError::Persistence(error) => error.into(),
            RequestRecordReadError::InvalidInput(message) => Self::ParamInvalid(message),
            RequestRecordReadError::QueryBusy => Self::FactQueryBusy,
            RequestRecordReadError::QueryTimeout => {
                Self::DatabaseFatal(Some("record query timed out".into()))
            }
        }
    }
}

impl From<crate::service::admin::transform_diagnostics::TransformDiagnosticsAdminError>
    for ManagerApiError
{
    fn from(
        error: crate::service::admin::transform_diagnostics::TransformDiagnosticsAdminError,
    ) -> Self {
        use crate::service::admin::transform_diagnostics::TransformDiagnosticsAdminError;
        use cyder_database::error::PersistenceError;

        match error {
            TransformDiagnosticsAdminError::InvalidWindowBoundary => Self::ParamInvalid(Some(
                "Transform diagnostics window boundary is invalid".to_string(),
            )),
            TransformDiagnosticsAdminError::Persistence(PersistenceError::InternalServerError(
                _,
            )) => {
                crate::error_event!("transform_diagnostics.manager_persisted_data_invalid");
                Self::InternalServerError(None)
            }
            TransformDiagnosticsAdminError::Persistence(error) => error.into(),
        }
    }
}

impl From<crate::service::metrics::MetricsError> for ManagerApiError {
    fn from(error: crate::service::metrics::MetricsError) -> Self {
        use crate::service::metrics::MetricsError;

        match error {
            MetricsError::Persistence(error) => error.into(),
            MetricsError::InvalidInput(message) => Self::ParamInvalid(message),
            MetricsError::ReadBusy => Self::FactQueryBusy,
            MetricsError::ReadTimeout => Self::DatabaseFatal(Some("fact query timed out".into())),
            MetricsError::ReadFailed(message) => Self::DatabaseFatal(Some(message)),
        }
    }
}

impl From<crate::service::request_patch::RequestPatchCacheError> for ManagerApiError {
    fn from(error: crate::service::request_patch::RequestPatchCacheError) -> Self {
        use crate::service::request_patch::RequestPatchCacheError;

        match error {
            RequestPatchCacheError::Validation(error) => Self::ParamInvalid(error.into_message()),
            RequestPatchCacheError::InvalidInput(message) => Self::ParamInvalid(message),
        }
    }
}

impl IntoResponse for ManagerApiError {
    fn into_response(self) -> Response {
        match &self {
            ManagerApiError::DatabaseFatal(_) => {
                crate::error_event!("manager.database_operation_failed");
            }
            ManagerApiError::StoreError(_) => {
                crate::error_event!("manager.store_operation_failed");
            }
            ManagerApiError::RuntimeSyncFailed(resource) => {
                crate::error_event!(
                    "manager.runtime_sync_failed",
                    committed = true,
                    resource = runtime_sync_resource_name(resource),
                );
            }
            ManagerApiError::UserSavedResultUnavailable { user_id, revision } => {
                crate::warn_event!(
                    "manager.user_saved_result_unavailable",
                    user_id = user_id,
                    revision = revision,
                    committed = true
                );
            }
            _ => {}
        }
        match self {
            ManagerApiError::ModelDiscoveryBusy => {
                return (StatusCode::TOO_MANY_REQUESTS, Json(json!({"code":1243,"symbol":"MODEL_DISCOVERY_BUSY","msg":"model directory read capacity is busy; retry after the active read finishes"}))).into_response();
            }
            ManagerApiError::ModelDiscoveryUnavailable => {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"code":1244,"symbol":"MODEL_DISCOVERY_UNAVAILABLE","msg":"saved model directory context is unavailable"}))).into_response();
            }
            ManagerApiError::ModelDiscoveryTooLarge => {
                return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"code":1245,"symbol":"MODEL_DISCOVERY_BODY_TOO_LARGE","msg":"model directory request exceeds its body limit"}))).into_response();
            }
            ManagerApiError::ModelBatchTooLarge => {
                return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"code":1247,"symbol":"MODEL_BATCH_BODY_TOO_LARGE","msg":"model batch exceeds its body limit"}))).into_response();
            }
            ManagerApiError::ModelImportTooLarge => {
                return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"code":1246,"symbol":"MODEL_IMPORT_BODY_TOO_LARGE","msg":"default model import exceeds its body limit"}))).into_response();
            }
            ManagerApiError::UserKeyPolicyRevisionConflict => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1234,
                        "symbol": "USER_KEY_POLICY_REVISION_CONFLICT",
                        "msg": "Key limit revision changed; reload before retrying",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserKeyLimitExceeded {
                active_key_roots,
                max_keys_per_user,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1235,
                        "symbol": "USER_KEY_LIMIT_EXCEEDED",
                        "msg": "User Key limit reached",
                        "active_key_roots": active_key_roots,
                        "max_keys_per_user": max_keys_per_user,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserGroupRevisionConflict => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1230,
                        "symbol": "USER_GROUP_REVISION_CONFLICT",
                        "msg": "group revision changed; reload before retrying",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserGroupNameConflict => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1233,
                        "symbol": "USER_GROUP_NAME_CONFLICT",
                        "msg": "group name already exists",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserDefaultGroupRevisionConflict => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code":1231,"symbol":"USER_DEFAULT_GROUP_REVISION_CONFLICT",
                        "msg":"default group revision changed; reload before retrying",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserModelAccessUnavailable => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({
                        "code": 1232,
                        "symbol": "USER_MODEL_ACCESS_UNAVAILABLE",
                        "msg": "group access is unavailable; inspect current state before retrying",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::PricingScheduleRevisionConflict => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1217,
                        "symbol": "PRICING_SCHEDULE_REVISION_CONFLICT",
                        "msg": "pricing schedule revision changed",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::PriceSimulationContextConflict => {
                return (StatusCode::CONFLICT, Json(json!({"code":1240,"symbol":"PRICE_SIMULATION_CONTEXT_CONFLICT","msg":"price context changed; reload saved configuration and retry"}))).into_response();
            }
            ManagerApiError::PriceSimulationUnavailable => {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"code":1241,"symbol":"PRICE_SIMULATION_UNAVAILABLE","msg":"price simulation read unavailable"}))).into_response();
            }
            ManagerApiError::PriceSimulationTooLarge => {
                return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({"code":1242,"symbol":"PRICE_SIMULATION_BODY_TOO_LARGE","msg":"price simulation body exceeds 4 MiB"}))).into_response();
            }
            ManagerApiError::PricingScheduleReferenced(references) => {
                return (StatusCode::CONFLICT, Json(json!({
                    "code": 1216,
                    "symbol": "PRICING_SCHEDULE_REFERENCED",
                    "msg": "cancelling this version would leave a referenced Rate Card without an effective schedule version",
                    "references": references,
                }))).into_response();
            }
            ManagerApiError::LogicalPublicNameConflict {
                public_name,
                owners,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1210,
                        "symbol": "LOGICAL_PUBLIC_NAME_CONFLICT",
                        "msg": "logical public name is already reserved",
                        "public_name": public_name,
                        "owners": owners,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::LogicalModelRevisionConflict {
                logical_model_id,
                expected_revision,
                actual_revision,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1211,
                        "symbol": "LOGICAL_MODEL_REVISION_CONFLICT",
                        "msg": "Logical Model revision is stale",
                        "logical_model_id": logical_model_id,
                        "expected_revision": expected_revision,
                        "actual_revision": actual_revision,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::ProviderCredentialRevisionConflict {
                provider_id,
                credential_id,
                expected_revision,
                actual_revision,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1216,
                        "symbol": "PROVIDER_CREDENTIAL_REVISION_CONFLICT",
                        "msg": "Provider credential revision is stale",
                        "provider_id": provider_id,
                        "credential_id": credential_id,
                        "expected_revision": expected_revision,
                        "actual_revision": actual_revision,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::ProviderRevisionConflict {
                provider_id,
                expected_revision,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1216,
                        "symbol": "PROVIDER_REVISION_CONFLICT",
                        "msg": "Provider revision is stale",
                        "provider_id": provider_id,
                        "expected_revision": expected_revision,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::LogicalModelTargetInUse {
                resource_type,
                resource_id,
                references,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1212,
                        "symbol": "LOGICAL_MODEL_TARGET_IN_USE",
                        "msg": "resource cannot be deleted while active Logical Models reference its physical Models",
                        "resource": {
                            "type": resource_type,
                            "id": resource_id,
                        },
                        "references": references,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::PublicNameStateConflict { root } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1214,
                        "symbol": "PUBLIC_NAME_STATE_CONFLICT",
                        "msg": "public-name state changed after preview",
                        "reason": "STATE_CHANGED",
                        "root": {
                            "type": public_name_root_kind_name(root.kind),
                            "id": root.id,
                        },
                    })),
                )
                    .into_response();
            }
            ManagerApiError::PublicNamePreviewRequired {
                operation,
                root_type,
                root_id,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1215,
                        "symbol": "PUBLIC_NAME_PREVIEW_REQUIRED",
                        "msg": "public-name mutation requires Preview/Apply",
                        "required_operation": operation,
                        "root": {
                            "type": root_type,
                            "id": root_id,
                        },
                    })),
                )
                    .into_response();
            }
            ManagerApiError::ModelsCatalogUnavailable => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({
                        "code": 1220,
                        "symbol": "MODELS_CATALOG_UNAVAILABLE",
                        "msg": "Models Catalog is not in a trusted readable state",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::ModelAvailabilityInvariant => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({
                        "code": 1221,
                        "symbol": "MODEL_AVAILABILITY_INVARIANT",
                        "msg": "Model Availability snapshot is internally inconsistent",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::DiagnosticSettingsSaved { revision } => {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({
                    "code": 1236,
                    "symbol": "MODEL_DIAGNOSTIC_SETTINGS_COMMITTED_RESULT_UNAVAILABLE",
                    "msg": "diagnostic settings were saved; read current settings before another command",
                    "committed": true,
                    "resource": { "type": "DIAGNOSTIC_SETTINGS", "revision": revision },
                }))).into_response();
            }
            ManagerApiError::DiagnosticSettingsRevisionConflict {
                expected_revision,
                actual_revision,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1223,
                        "symbol": "MODEL_DIAGNOSTIC_SETTINGS_REVISION_CONFLICT",
                        "msg": "model diagnostic settings revision is stale",
                        "expected_revision": expected_revision,
                        "actual_revision": actual_revision,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::DiagnosticApiKeyUnavailable { availability } => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({
                        "code": 1224,
                        "symbol": "MODEL_DIAGNOSTIC_API_KEY_UNAVAILABLE",
                        "msg": "the selected model diagnostic consumer API key is unavailable",
                        "availability": availability,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::DiagnosticPlanStale => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1225,
                        "symbol": "MODEL_DIAGNOSTIC_PLAN_STALE",
                        "msg": "the diagnostic plan changed after preview",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::DiagnosticCredentialInvalid { reason } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1226,
                        "symbol": "MODEL_DIAGNOSTIC_CREDENTIAL_INVALID",
                        "msg": reason,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::DiagnosticBusy => {
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({
                        "code": 1227,
                        "symbol": "MODEL_DIAGNOSTIC_BUSY",
                        "msg": "three diagnostic cases are already running",
                    })),
                )
                    .into_response();
            }
            ManagerApiError::UserSavedResultUnavailable { user_id, revision } => {
                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"code":1547,"symbol":"USER_COMMITTED_RESULT_UNAVAILABLE","msg":"User command saved; read back current state before a new command","committed":true,"resource":{"type":"USER","id":user_id,"revision":revision}}))).into_response();
            }
            ManagerApiError::UserCommandSavedResultUnavailable {
                user_id,
                resource,
                id,
                revision,
            } => {
                use crate::service::admin::user::UserSavedResource;
                let (code, symbol, kind) = match resource {
                    UserSavedResource::Wallet => (
                        1548,
                        "USER_WALLET_COMMITTED_RESULT_UNAVAILABLE",
                        "USER_WALLET",
                    ),
                    UserSavedResource::Plan => {
                        (1549, "USER_PLAN_COMMITTED_RESULT_UNAVAILABLE", "USER_PLAN")
                    }
                    UserSavedResource::Key => {
                        (1550, "USER_KEY_COMMITTED_RESULT_UNAVAILABLE", "USER_KEY")
                    }
                };
                let mut resource = json!({"type":kind,"user_id":user_id,"revision":revision});
                if let Some(id) = id {
                    resource["id"] = json!(id);
                }
                return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"code":code,"symbol":symbol,"msg":"User command saved; read back current state before a new command","committed":true,"resource":resource}))).into_response();
            }
            ManagerApiError::RuntimeSyncFailed(resource) => {
                let resource = match resource {
                    ManagerRuntimeSyncResource::LogicalModel { id, revision } => json!({
                        "type": "LOGICAL_MODEL",
                        "id": id,
                        "revision": revision,
                    }),
                    ManagerRuntimeSyncResource::ApiKeySnapshot { id, updated_at } => json!({
                        "type": "API_KEY_SNAPSHOT",
                        "id": id,
                        "updated_at": updated_at,
                    }),
                    ManagerRuntimeSyncResource::Model { receipt } => json!({
                        "type": "MODEL",
                        "receipt": receipt,
                    }),
                    ManagerRuntimeSyncResource::Provider { receipt } => json!({
                        "type": "PROVIDER",
                        "receipt": receipt,
                    }),
                    ManagerRuntimeSyncResource::RequestPatch { receipt } => json!({
                        "type": "REQUEST_PATCH",
                        "receipt": receipt,
                    }),
                    ManagerRuntimeSyncResource::PricingSchedule { id } => json!({
                        "type": "PRICING_SCHEDULE",
                        "id": id,
                    }),
                    ManagerRuntimeSyncResource::UserGroupAccess => json!({
                        "type": "USER_GROUP_ACCESS",
                    }),
                };
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({
                        "code": 1202,
                        "symbol": "RUNTIME_SYNC_FAILED",
                        "msg": "database mutation committed, but the runtime snapshot is fail-closed",
                        "committed": true,
                        "resource": resource,
                    })),
                )
                    .into_response();
            }
            error => return simple_manager_error_response(error),
        }
    }
}

fn runtime_sync_resource_name(resource: &ManagerRuntimeSyncResource) -> &'static str {
    match resource {
        ManagerRuntimeSyncResource::LogicalModel { .. } => "logical_model",
        ManagerRuntimeSyncResource::ApiKeySnapshot { .. } => "api_key_snapshot",
        ManagerRuntimeSyncResource::Model { .. } => "model",
        ManagerRuntimeSyncResource::Provider { .. } => "provider",
        ManagerRuntimeSyncResource::RequestPatch { .. } => "request_patch",
        ManagerRuntimeSyncResource::PricingSchedule { .. } => "pricing_schedule",
        ManagerRuntimeSyncResource::UserGroupAccess => "user_group_access",
    }
}

fn public_name_root_kind_name(
    kind: cyder_domain::logical_model::LogicalPublicNameImpactRootKind,
) -> &'static str {
    use cyder_domain::logical_model::LogicalPublicNameImpactRootKind;

    match kind {
        LogicalPublicNameImpactRootKind::LogicalModel => "LOGICAL_MODEL",
        LogicalPublicNameImpactRootKind::Model => "MODEL",
        LogicalPublicNameImpactRootKind::Provider => "PROVIDER",
        LogicalPublicNameImpactRootKind::PatchVariant => "PATCH_VARIANT",
    }
}

fn simple_manager_error_response(error: ManagerApiError) -> Response {
    let (status, error_code, error_message) = match error {
            ManagerApiError::ParamInvalid(msg) => (
                StatusCode::BAD_REQUEST,
                1001,
                msg.unwrap_or("request params invalid".to_string()),
            ),
            ManagerApiError::DatabaseFatal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "database operation failed".to_string(),
            ),
            ManagerApiError::DatabaseDup(msg) => (
                StatusCode::BAD_REQUEST,
                1101,
                msg.unwrap_or("some unique keys have conflicted".to_string()),
            ),
            ManagerApiError::NotFound(msg) => (
                StatusCode::NOT_FOUND,
                1002,
                msg.unwrap_or("data not found".to_string()),
            ),
            ManagerApiError::ApiKeySecretUnavailable => (
                StatusCode::CONFLICT,
                1004,
                "api key secret is unavailable".to_string(),
            ),
            ManagerApiError::ProviderApiKeySecretUnavailable => (
                StatusCode::CONFLICT,
                1005,
                "provider Credential Secret is unavailable; create a new credential".to_string(),
            ),
            ManagerApiError::ProviderRuntimeRefreshFailed => (
                StatusCode::SERVICE_UNAVAILABLE,
                1201,
                "provider configuration was committed, but runtime refresh failed; the provider is fail-closed"
                    .to_string(),
            ),
            ManagerApiError::ProviderBalanceUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1222,
                "Provider balance queries are unavailable while the service is shutting down"
                    .to_string(),
            ),
            ManagerApiError::LogicalPublicNameConflict { .. }
            | ManagerApiError::LogicalModelRevisionConflict { .. }
            | ManagerApiError::ProviderRevisionConflict { .. }
            | ManagerApiError::ProviderCredentialRevisionConflict { .. }
            | ManagerApiError::LogicalModelTargetInUse { .. }
            | ManagerApiError::PublicNameStateConflict { .. }
            | ManagerApiError::PublicNamePreviewRequired { .. }
            | ManagerApiError::ModelsCatalogUnavailable
            | ManagerApiError::ModelAvailabilityInvariant
            | ManagerApiError::DiagnosticSettingsRevisionConflict { .. }
            | ManagerApiError::DiagnosticSettingsSaved { .. }
            | ManagerApiError::DiagnosticApiKeyUnavailable { .. }
            | ManagerApiError::DiagnosticPlanStale
            | ManagerApiError::DiagnosticCredentialInvalid { .. }
            | ManagerApiError::DiagnosticBusy
            | ManagerApiError::PricingScheduleReferenced(_)
            | ManagerApiError::PricingScheduleRevisionConflict
            | ManagerApiError::PriceSimulationContextConflict
            | ManagerApiError::PriceSimulationUnavailable
            | ManagerApiError::PriceSimulationTooLarge
            | ManagerApiError::ModelDiscoveryBusy
            | ManagerApiError::ModelDiscoveryUnavailable
            | ManagerApiError::ModelDiscoveryTooLarge
            | ManagerApiError::ModelBatchTooLarge
            | ManagerApiError::ModelImportTooLarge
            | ManagerApiError::UserSavedResultUnavailable { .. }
            | ManagerApiError::UserCommandSavedResultUnavailable { .. }
            | ManagerApiError::RuntimeSyncFailed(_)
            | ManagerApiError::UserGroupRevisionConflict
            | ManagerApiError::UserGroupNameConflict
            | ManagerApiError::UserDefaultGroupRevisionConflict
            | ManagerApiError::UserModelAccessUnavailable
            | ManagerApiError::UserKeyPolicyRevisionConflict
            | ManagerApiError::UserKeyLimitExceeded { .. } => {
                unreachable!("structured Manager errors are handled before simple errors")
            }
            ManagerApiError::Unauthorized(msg) => (
                StatusCode::UNAUTHORIZED,
                1003,
                msg.unwrap_or("Unauthorized".to_string()),
            ),
            ManagerApiError::Forbidden(msg) => (
                StatusCode::FORBIDDEN,
                1006,
                msg.unwrap_or("Forbidden".to_string()),
            ),
            ManagerApiError::StoreError(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                1200, // New error code category for store errors
                "application cache/store operation failed".to_string(),
            ),
            ManagerApiError::FactQueryBusy => (StatusCode::SERVICE_UNAVAILABLE, 1002, "fact query capacity exceeded".to_string()),
            ManagerApiError::InternalServerError(msg) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                0,
                msg.unwrap_or("internal server error".to_string()),
            ),
        };
    let body = Json(json!({
        "code": error_code,
        "msg": error_message,
    }));
    (status, body).into_response()
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};

    use super::{ManagerApiError, ManagerLogicalModelTargetReference, ManagerRuntimeSyncResource};
    use cyder_database::error::PersistenceError;

    #[tokio::test]
    async fn saved_user_children_preserve_real_key_ids_and_user_owned_wallet_plan_identity() {
        use crate::service::admin::user::{UserAdminError, UserSavedResource};
        for (kind, id, code) in [
            (UserSavedResource::Wallet, None, 1548),
            (UserSavedResource::Plan, None, 1549),
            (UserSavedResource::Key, Some(99), 1550),
        ] {
            let response = ManagerApiError::from(UserAdminError::SavedCommand {
                user_id: 7,
                resource: kind,
                id,
                revision: 3,
            })
            .into_response();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let body = to_bytes(response.into_body(), 2048).await.unwrap();
            let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(json["code"], code);
            assert_eq!(json["committed"], true);
            assert_eq!(json["resource"]["user_id"], 7);
            assert_eq!(json["resource"]["revision"], 3);
            assert_eq!(
                json["resource"].get("id").cloned(),
                id.map(serde_json::Value::from)
            );
        }
    }

    #[tokio::test]
    async fn phase1_provider_credential_conflict_returns_409_with_actual_identity_and_revision() {
        let response = ManagerApiError::from(
            crate::service::admin::provider::ProviderAdminError::CredentialRevisionConflict {
                provider_id: 3,
                credential_id: 9,
                expected_revision: 7,
                actual_revision: 8,
            },
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["code"], 1216);
        assert_eq!(value["symbol"], "PROVIDER_CREDENTIAL_REVISION_CONFLICT");
        assert_eq!(value["credential_id"], 9);
        assert_eq!(value["expected_revision"], 7);
        assert_eq!(value["actual_revision"], 8);
        assert!(
            !String::from_utf8(bytes.to_vec())
                .unwrap()
                .contains("secret")
        );
    }

    #[tokio::test]
    async fn manager_api_error_status_and_code_contract_is_stable() {
        let cases = [
            (
                ManagerApiError::ParamInvalid(None),
                StatusCode::BAD_REQUEST,
                1001,
            ),
            (
                ManagerApiError::DatabaseFatal(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
            ),
            (
                ManagerApiError::DatabaseDup(None),
                StatusCode::BAD_REQUEST,
                1101,
            ),
            (ManagerApiError::NotFound(None), StatusCode::NOT_FOUND, 1002),
            (
                ManagerApiError::ApiKeySecretUnavailable,
                StatusCode::CONFLICT,
                1004,
            ),
            (
                ManagerApiError::ProviderApiKeySecretUnavailable,
                StatusCode::CONFLICT,
                1005,
            ),
            (
                ManagerApiError::ProviderRuntimeRefreshFailed,
                StatusCode::SERVICE_UNAVAILABLE,
                1201,
            ),
            (
                ManagerApiError::Unauthorized(None),
                StatusCode::UNAUTHORIZED,
                1003,
            ),
            (
                ManagerApiError::StoreError(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                1200,
            ),
            (
                ManagerApiError::InternalServerError(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                0,
            ),
        ];

        for (error, expected_status, expected_code) in cases {
            let response = error.into_response();
            assert_eq!(response.status(), expected_status);
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("manager error response body should read");
            let body: serde_json::Value =
                serde_json::from_slice(&body).expect("manager error response should be JSON");
            assert_eq!(body["code"], expected_code);
            assert!(
                body["msg"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty())
            );
        }

        for (error, expected_message, forbidden) in [
            (
                ManagerApiError::DatabaseFatal(Some(
                    "SQL failure in /private/database/path".to_string(),
                )),
                "database operation failed",
                "/private/database/path",
            ),
            (
                ManagerApiError::StoreError(Some(
                    "redis://credential@private-cache.example".to_string(),
                )),
                "application cache/store operation failed",
                "credential@private-cache.example",
            ),
        ] {
            let response = error.into_response();
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["msg"], expected_message);
            assert!(!serde_json::to_string(&body).unwrap().contains(forbidden));
        }
    }

    #[tokio::test]
    async fn persistence_errors_map_up_without_changing_manager_wire_categories() {
        let cases = [
            (
                PersistenceError::ParamInvalid(Some("invalid field".to_string())),
                StatusCode::BAD_REQUEST,
                1001,
                "invalid field",
            ),
            (
                PersistenceError::DatabaseDup(Some("duplicate name".to_string())),
                StatusCode::BAD_REQUEST,
                1101,
                "duplicate name",
            ),
            (
                PersistenceError::NotFound(Some("missing model".to_string())),
                StatusCode::NOT_FOUND,
                1002,
                "missing model",
            ),
            (
                PersistenceError::DatabaseFatal(Some("private SQL detail".to_string())),
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "database operation failed",
            ),
        ];

        for (error, expected_status, expected_code, expected_message) in cases {
            let response = ManagerApiError::from(error).into_response();
            assert_eq!(response.status(), expected_status);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], expected_code);
            assert_eq!(body["msg"], expected_message);
            assert!(
                !serde_json::to_string(&body)
                    .unwrap()
                    .contains("private SQL detail")
            );
        }
    }

    #[tokio::test]
    async fn transform_diagnostics_errors_use_existing_safe_manager_categories() {
        use crate::service::admin::transform_diagnostics::TransformDiagnosticsAdminError;

        let cases = [
            (
                TransformDiagnosticsAdminError::InvalidWindowBoundary,
                StatusCode::BAD_REQUEST,
                1001,
                "Transform diagnostics window boundary is invalid",
                None,
            ),
            (
                TransformDiagnosticsAdminError::Persistence(PersistenceError::DatabaseFatal(Some(
                    "private SQL and connection detail".to_string(),
                ))),
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "database operation failed",
                Some("private SQL and connection detail"),
            ),
            (
                TransformDiagnosticsAdminError::Persistence(PersistenceError::InternalServerError(
                    Some("corrupt persisted Issue tuple".to_string()),
                )),
                StatusCode::INTERNAL_SERVER_ERROR,
                0,
                "internal server error",
                Some("corrupt persisted Issue tuple"),
            ),
        ];

        for (error, status, code, message, forbidden) in cases {
            let response = ManagerApiError::from(error).into_response();
            assert_eq!(response.status(), status);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], code);
            assert_eq!(body["msg"], message);
            if let Some(forbidden) = forbidden {
                assert!(!serde_json::to_string(&body).unwrap().contains(forbidden));
            }
        }
    }

    #[tokio::test]
    async fn logical_conflicts_and_runtime_sync_errors_expose_only_recovery_facts() {
        let response = ManagerApiError::LogicalPublicNameConflict {
            public_name: "PublicChat/fast".to_string(),
            owners: vec![
                cyder_database::logical_public_name::LogicalPublicNameConflictOwner {
                    logical_model_id: 41,
                    base_name: "PublicChat".to_string(),
                },
            ],
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1210);
        assert_eq!(body["symbol"], "LOGICAL_PUBLIC_NAME_CONFLICT");
        assert_eq!(body["public_name"], "PublicChat/fast");
        assert_eq!(
            body["owners"],
            serde_json::json!([{"logical_model_id": 41, "base_name": "PublicChat"}])
        );

        let response = ManagerApiError::PublicNameStateConflict {
            root: cyder_domain::logical_model::LogicalPublicNameImpactRoot {
                kind: cyder_domain::logical_model::LogicalPublicNameImpactRootKind::Provider,
                id: 52,
                affected_logical_model_ids: Vec::new(),
                affected_provider_ids: vec![52],
                affected_variant_ids: Vec::new(),
            },
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1214);
        assert_eq!(body["symbol"], "PUBLIC_NAME_STATE_CONFLICT");
        assert_eq!(
            body["root"],
            serde_json::json!({"type": "PROVIDER", "id": 52})
        );

        let response = ManagerApiError::PublicNamePreviewRequired {
            operation: "PATCH_VARIANT_DELETE",
            root_type: "PATCH_VARIANT",
            root_id: 53,
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1215);
        assert_eq!(body["symbol"], "PUBLIC_NAME_PREVIEW_REQUIRED");
        assert_eq!(body["required_operation"], "PATCH_VARIANT_DELETE");
        assert_eq!(
            body["root"],
            serde_json::json!({"type": "PATCH_VARIANT", "id": 53})
        );

        let response = ManagerApiError::LogicalModelRevisionConflict {
            logical_model_id: 41,
            expected_revision: 3,
            actual_revision: 4,
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1211);
        assert_eq!(body["logical_model_id"], 41);
        assert_eq!(body["expected_revision"], 3);
        assert_eq!(body["actual_revision"], 4);

        let response = ManagerApiError::from(
            crate::service::admin::logical_model::LogicalModelAdminError::RevisionConflict {
                logical_model_id: 43,
                expected_revision: 7,
                actual_revision: 8,
            },
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1211);
        assert_eq!(body["logical_model_id"], 43);
        assert_eq!(body["expected_revision"], 7);
        assert_eq!(body["actual_revision"], 8);

        let response = ManagerApiError::ProviderRevisionConflict {
            provider_id: 42,
            expected_revision: 5,
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1216);
        assert_eq!(body["symbol"], "PROVIDER_REVISION_CONFLICT");
        assert_eq!(body["provider_id"], 42);
        assert_eq!(body["expected_revision"], 5);

        let response = ManagerApiError::LogicalModelTargetInUse {
            resource_type: "PROVIDER",
            resource_id: 71,
            references: vec![
                ManagerLogicalModelTargetReference {
                    logical_model_id: 81,
                    target_model_id: 91,
                },
                ManagerLogicalModelTargetReference {
                    logical_model_id: 82,
                    target_model_id: 92,
                },
            ],
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1212);
        assert_eq!(body["symbol"], "LOGICAL_MODEL_TARGET_IN_USE");
        assert_eq!(
            body["resource"],
            serde_json::json!({"type": "PROVIDER", "id": 71})
        );
        assert_eq!(
            body["references"],
            serde_json::json!([
                {"logical_model_id": 81, "target_model_id": 91},
                {"logical_model_id": 82, "target_model_id": 92}
            ])
        );

        let response = ManagerApiError::from(
            crate::service::admin::provider::ProviderAdminError::LogicalModelReferences {
                provider_id: 74,
                references: vec![cyder_database::provider::LogicalModelTargetReference {
                    logical_model_id: 84,
                    target_model_id: 94,
                }],
            },
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["resource"],
            serde_json::json!({"type": "PROVIDER", "id": 74})
        );
        assert_eq!(
            body["references"],
            serde_json::json!([{"logical_model_id": 84, "target_model_id": 94}])
        );

        for (resource, expected_type, version_field, version) in [
            (
                ManagerRuntimeSyncResource::LogicalModel {
                    id: 51,
                    revision: 6,
                },
                "LOGICAL_MODEL",
                "revision",
                6,
            ),
            (
                ManagerRuntimeSyncResource::ApiKeySnapshot {
                    id: 61,
                    updated_at: 7,
                },
                "API_KEY_SNAPSHOT",
                "updated_at",
                7,
            ),
        ] {
            let response = ManagerApiError::RuntimeSyncFailed(resource).into_response();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], 1202);
            assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
            assert_eq!(body["committed"], true);
            assert_eq!(body["resource"]["type"], expected_type);
            assert_eq!(body["resource"][version_field], version);
        }

        let api_key_error = crate::service::admin::api_key::ApiKeyAdminError::RuntimeSync {
            id: 71,
            updated_at: 8,
            source: crate::service::catalog::CatalogSyncError {
                stage: crate::service::catalog::CatalogSyncStage::Publish,
                committed: true,
                source: crate::service::app_state::AppStoreError::CacheError(
                    "redis://credential@private-cache.example".to_string(),
                ),
            },
        };
        let response = ManagerApiError::from(api_key_error).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["resource"]["type"], "API_KEY_SNAPSHOT");
        assert_eq!(body["resource"]["id"], 71);
        assert_eq!(body["resource"]["updated_at"], 8);
        assert!(!serde_json::to_string(&body).unwrap().contains("credential"));

        let response =
            ManagerApiError::from(crate::service::admin::model::ModelAdminError::RuntimeSync {
                receipt: crate::service::admin::model::ModelAdminCommitReceipt {
                    resource_kind: "model",
                    resource_id: 81,
                    revision: None,
                },
            })
            .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1202);
        assert_eq!(body["committed"], true);
        assert_eq!(body["resource"]["type"], "MODEL");
        assert_eq!(body["resource"]["receipt"]["resource_kind"], "model");
        assert_eq!(body["resource"]["receipt"]["resource_id"], 81);

        let response = ManagerApiError::from(
            crate::service::admin::provider::ProviderAdminError::RuntimeSync {
                receipt: crate::service::admin::provider::ProviderAdminCommitReceipt {
                    resource_kind: "provider",
                    resource_id: 82,
                    revision: None,
                },
            },
        )
        .into_response();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1202);
        assert_eq!(body["resource"]["type"], "PROVIDER");
        assert_eq!(body["resource"]["receipt"]["resource_id"], 82);

        let response = ManagerApiError::from(
            crate::service::admin::request_patch::RequestPatchAdminError::RuntimeSync {
                receipt: crate::service::admin::request_patch::RequestPatchAdminCommitReceipt {
                    resource_kind: "request_patch_variant",
                    resource_id: 83,
                    revision: None,
                },
            },
        )
        .into_response();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1202);
        assert_eq!(body["resource"]["type"], "REQUEST_PATCH");
        assert_eq!(body["resource"]["receipt"]["resource_id"], 83);

        let response =
            ManagerApiError::from(crate::service::admin::model::ModelAdminError::Internal)
                .into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 0);
        assert_ne!(body["committed"], true);
    }
}

impl From<crate::service::admin::model::ModelCommandError> for ManagerApiError {
    fn from(error: crate::service::admin::model::ModelCommandError) -> Self {
        match error {
            crate::service::admin::model::ModelCommandError::InvalidInput(message) => {
                Self::ParamInvalid(Some(message.into()))
            }
            crate::service::admin::model::ModelCommandError::AuditUnavailable => {
                Self::InternalServerError(Some("operation audit unavailable".into()))
            }
        }
    }
}
