//! Candidate Manager owner for User, its wallet, and subordinate Keys.
//! The route is attached with the coordinated Schema/runtime cutover.

use std::sync::Arc;

#[cfg(test)]
use cyder_database::user::CreateUserInput;
use cyder_database::{
    api_key::{ApiKeyIssuance, ApiKeyRepository, generate_api_key_secret},
    credit_replenishment::{
        CreditReplenishmentRepositoryError, user::UserCreditReplenishmentRepository,
    },
    error::PersistenceError,
    runtime::DatabaseRuntime,
    user::{
        CreateUserKeyInput, UpdateUserKeyInput, UserAccountSnapshot, UserKeyRepository,
        UserKeySnapshot, UserRepository, UserRepositoryError, UserSearch,
        UserWalletAdjustmentInput, UserWalletRepository,
    },
};
use cyder_domain::{
    cost::{MoneyOutputError, picos_to_json_safe_micros},
    credit::CreditReplenishmentPlanPayload,
    credit::{
        AccountCurrency, CreditAdjustmentOperation, ManagerAmountMicros, parse_credit_operation_id,
    },
    enums::{Action, CreditAccountStatus},
    user::UserUpdateDraft,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    config::DownstreamSecretMode,
    service::{
        catalog::CatalogService,
        runtime::credit::CreditRuntimeService,
        runtime::user_governance::{UserGovernanceService, UserPolicyUpdateError},
        secret_encryption::{
            EncryptedSecret, SecretDomain, SecretEncryptionService, SensitiveSecret,
        },
        user_keys::{KeyCommandSource, UserKeyCommandError, UserKeyCommandService},
    },
};

use super::audit::{MutationCommandActor, PreparedMutationAudit};
use super::await_cancellation_safe;
use super::credit_account::{CreditReplenishmentPlanView, project_plan};
use crate::service::operation_audit::{OperationAuditService, VerifiedOperationActor};
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};

#[derive(Clone, Copy, Debug)]
pub enum UserSavedResource {
    Wallet,
    Plan,
    Key,
}

#[derive(Debug, Error)]
pub enum UserAdminError {
    #[error(transparent)]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error("User {user_id} revision {revision} saved; read back current state")]
    SavedUser { user_id: i64, revision: i64 },
    #[error("User {user_id} {resource:?} {id} revision {revision} saved; read back current state")]
    SavedCommand {
        user_id: i64,
        resource: UserSavedResource,
        id: i64,
        revision: i64,
    },
    #[cfg(not(test))]
    #[error(transparent)]
    Credential(#[from] crate::service::auth::CredentialMutationError),
    #[cfg(not(test))]
    #[error(transparent)]
    AuthRepository(#[from] cyder_database::user_auth::UserAuthRepositoryError),
    #[error(transparent)]
    Repository(#[from] UserRepositoryError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Replenishment(#[from] CreditReplenishmentRepositoryError),
    #[error(transparent)]
    Policy(#[from] UserPolicyUpdateError),
    #[error(transparent)]
    Money(#[from] MoneyOutputError),
    #[error("invalid User command: {0}")]
    InvalidInput(String),
    #[error("User mutation task failed before publishing its state")]
    MutationTask,
    #[error("User {user_id} committed but runtime policy publication failed: {cause}")]
    CommittedButUnpublished { user_id: i64, cause: String },
    #[error("failed to protect API Key credential")]
    SecretProtection,
    #[error("API Key credential cannot be revealed")]
    SecretUnavailable,
    #[error(transparent)]
    KeyPolicy(#[from] cyder_database::user_key_policy::UserKeyPolicyRepositoryError),
}

impl From<UserKeyCommandError> for UserAdminError {
    fn from(error: UserKeyCommandError) -> Self {
        match error {
            UserKeyCommandError::Audit(error) => Self::AuditUnavailable(error),
            UserKeyCommandError::Repository(error) => Self::Repository(error),
            UserKeyCommandError::Policy(error) => Self::KeyPolicy(error),
            UserKeyCommandError::Persistence(error) => Self::Persistence(error),
            UserKeyCommandError::CommittedButUnpublished {
                user_id,
                key_id,
                revision,
                ..
            } => Self::SavedCommand {
                user_id,
                resource: UserSavedResource::Key,
                id: key_id,
                revision,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUserRequest {
    pub username: String,
    pub nickname: String,
    pub currency_code: AccountCurrency,
    pub opening_balance_micros: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserRequest {
    pub expected_revision: i64,
    pub expected_policy_revision: i64,
    pub nickname: String,
    pub is_enabled: bool,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustUserWalletRequest {
    pub operation_id: String,
    pub operation: CreditAdjustmentOperation,
    pub amount_micros: i64,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateUserKeyRequest {
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserKeyRequest {
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserWalletView {
    pub account_id: i64,
    pub currency_code: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: i64,
    pub balance_revision: i64,
    pub available_amount_micros: i64,
    pub available_sub_micro_nonzero: bool,
    pub consumed_amount_micros: i64,
    pub consumed_sub_micro_nonzero: bool,
    pub unknown_exposure_count: i64,
    pub is_negative: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserWalletAdjustmentView {
    pub operation_id: String,
    pub created: bool,
    pub applied_delta_micros: i64,
    pub resulting_available_amount_micros: i64,
    pub wallet: UserWalletView,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserView {
    pub id: i64,
    pub username: String,
    pub nickname: String,
    pub is_enabled: bool,
    pub role: cyder_domain::user::UserRole,
    pub has_password: bool,
    pub credential_revision: i64,
    pub rate_limit_rpm: Option<i32>,
    pub max_concurrent_requests: Option<i32>,
    pub revision: i64,
    pub policy_revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub wallet: UserWalletView,
}

impl UserView {
    fn from_snapshot(snapshot: UserAccountSnapshot) -> Result<Self, UserAdminError> {
        let state = snapshot.user.state();
        let available_amount_micros =
            picos_to_json_safe_micros(i128::from(snapshot.available_amount_picos))?;
        let consumed_amount_micros =
            picos_to_json_safe_micros(i128::from(snapshot.consumed_amount_picos))?;
        Ok(Self {
            id: state.id,
            username: state.username,
            nickname: state.nickname,
            is_enabled: state.is_enabled,
            role: state.role,
            has_password: false,
            credential_revision: 0,
            rate_limit_rpm: snapshot.admission_policy.governance().rate_limit_rpm(),
            max_concurrent_requests: snapshot
                .admission_policy
                .governance()
                .max_concurrent_requests(),
            revision: state.revision,
            policy_revision: snapshot.admission_policy.revision(),
            created_at: state.created_at,
            updated_at: state.updated_at,
            wallet: UserWalletView {
                account_id: snapshot.account_id,
                currency_code: snapshot.currency,
                status: snapshot.account_status,
                revision: snapshot.account_revision,
                balance_revision: snapshot.balance_revision,
                available_amount_micros,
                available_sub_micro_nonzero: snapshot.available_amount_picos != 0
                    && available_amount_micros == 0,
                consumed_amount_micros,
                consumed_sub_micro_nonzero: snapshot.consumed_amount_picos != 0
                    && consumed_amount_micros == 0,
                unknown_exposure_count: snapshot.unknown_exposure_count,
                is_negative: snapshot.available_amount_picos < 0,
            },
        })
    }
}

#[cfg(not(test))]
#[derive(Serialize)]
pub struct UserCreatedResponse {
    pub user: UserView,
    pub password: String,
}

#[cfg(not(test))]
#[derive(Serialize)]
pub struct UserPasswordResetResponse {
    pub user_id: i64,
    pub credential_revision: i64,
    pub password: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserPage {
    pub items: Vec<UserView>,
    pub total: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserKeyView {
    pub id: i64,
    pub user_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub credential_id: i64,
    pub key_mask: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub can_reveal: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserKeyPage {
    pub items: Vec<UserKeyView>,
    pub total: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserKeyDetail {
    pub key: UserKeyView,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserKeyIssued {
    pub key: UserKeyView,
    pub api_key: String,
}

#[derive(Clone)]
pub struct UserAdminService {
    database: Arc<DatabaseRuntime>,
    catalog: Arc<CatalogService>,
    governance: Arc<UserGovernanceService>,
    credit_runtime: Arc<CreditRuntimeService>,
    secret_encryption: Arc<SecretEncryptionService>,
    timezone: chrono_tz::Tz,
    operation_audit: Arc<OperationAuditService>,
    #[cfg(not(test))]
    auth: Arc<crate::service::auth::AuthService>,
}

impl UserAdminService {
    #[cfg(not(test))]
    pub(crate) async fn mutate_user_security(
        &self,
        actor: &crate::service::operation_audit::VerifiedOperationActor,
        access_token: &str,
        approval_ticket: uuid::Uuid,
        user_id: i64,
        expected: cyder_domain::user::ExpectedUserRevisions,
        command: crate::service::auth::UserSecurityCommand,
    ) -> Result<
        crate::service::auth::UserSecurityResponse,
        crate::service::auth::UserSecurityMutationError,
    > {
        self.auth
            .mutate_user_security_audited(
                actor,
                access_token,
                approval_ticket,
                user_id,
                expected,
                command,
            )
            .await
    }

    #[cfg(not(test))]
    pub fn default_currency(&self) -> AccountCurrency {
        self.auth.default_currency()
    }

    #[cfg(not(test))]
    pub async fn reset_login_user_password(
        &self,
        actor: &crate::service::operation_audit::VerifiedOperationActor,
        user_id: i64,
        expected_credential_revision: i64,
    ) -> Result<UserPasswordResetResponse, UserAdminError> {
        let issued = self
            .auth
            .reset_user_password_audited(
                actor,
                crate::service::auth::ResetUserPassword {
                    user_id,
                    expected_credential_revision,
                },
            )
            .await?;
        Ok(UserPasswordResetResponse {
            user_id: issued.user_id,
            credential_revision: issued.credential_revision,
            password: issued.password.expose().to_owned(),
        })
    }

    #[cfg(not(test))]
    pub async fn create_login_user(
        &self,
        actor: &VerifiedOperationActor,
        request: crate::service::auth::CreateLoginUser,
    ) -> Result<UserCreatedResponse, UserAdminError> {
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(async move {
            let issued = service.auth.create_user_audited(&actor, request).await?;
            let user =
                service
                    .get_user(issued.user_id)
                    .await
                    .map_err(|_| UserAdminError::SavedUser {
                        user_id: issued.user_id,
                        revision: 0,
                    })?;
            Ok(UserCreatedResponse {
                user,
                password: issued.password.expose().to_owned(),
            })
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub fn new(
        database: Arc<DatabaseRuntime>,
        catalog: Arc<CatalogService>,
        governance: Arc<UserGovernanceService>,
        credit_runtime: Arc<CreditRuntimeService>,
        secret_encryption: Arc<SecretEncryptionService>,
        timezone: chrono_tz::Tz,
        operation_audit: Arc<OperationAuditService>,
        #[cfg(not(test))] auth: Arc<crate::service::auth::AuthService>,
    ) -> Self {
        Self {
            database,
            catalog,
            governance,
            credit_runtime,
            secret_encryption,
            timezone,
            operation_audit,
            #[cfg(not(test))]
            auth,
        }
    }

    fn key_view(&self, key: UserKeySnapshot) -> UserKeyView {
        UserKeyView {
            id: key.id,
            user_id: key.user_id,
            name: key.name,
            description: key.description,
            revision: key.revision,
            credential_id: key.credential_id,
            key_mask: key.key_mask,
            is_enabled: key.is_enabled,
            expires_at: key.expires_at,
            can_reveal: self.secret_encryption.can_reveal(
                key.secret_tuple_complete,
                key.secret_key_fingerprint.as_deref(),
            ),
        }
    }

    fn key_commands(&self) -> UserKeyCommandService {
        UserKeyCommandService::new(
            Arc::clone(&self.database),
            Arc::clone(&self.catalog),
            Arc::clone(&self.operation_audit),
        )
    }

    async fn publish_wallet(&self, account: &UserAccountSnapshot) -> Result<(), UserAdminError> {
        self.credit_runtime
            .publish_user_snapshot(account)
            .await
            .map_err(|error| UserAdminError::CommittedButUnpublished {
                user_id: account.user.id(),
                cause: format!(
                    "User wallet {} runtime publication failed: {error}",
                    account.account_id
                ),
            })?;
        Ok(())
    }

    #[cfg(test)]
    pub async fn create_user(
        &self,
        request: CreateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.create_user_owned(request).await })
            .await
            .map_err(|_| UserAdminError::MutationTask)?
    }

    #[cfg(test)]
    async fn create_user_owned(
        &self,
        request: CreateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        let opening_balance = ManagerAmountMicros::try_new(request.opening_balance_micros)
            .map_err(|error| UserAdminError::InvalidInput(error.to_string()))?;
        let snapshot = UserRepository::create_with_account(
            &self.database,
            CreateUserInput {
                username: request.username,
                nickname: request.nickname,
                currency: request.currency_code,
                opening_balance,
                created_at: chrono::Utc::now().timestamp_millis().max(0),
            },
        )
        .await?;
        self.governance
            .reconcile_user(snapshot.user.id())
            .await
            .map_err(|error| UserAdminError::CommittedButUnpublished {
                user_id: snapshot.user.id(),
                cause: error.to_string(),
            })?;
        self.publish_wallet(&snapshot).await?;
        UserView::from_snapshot(snapshot)
    }

    pub async fn get_user(&self, user_id: i64) -> Result<UserView, UserAdminError> {
        let mut view =
            UserView::from_snapshot(UserRepository::get(&self.database, user_id).await?)?;
        #[cfg(not(test))]
        {
            let credential =
                cyder_database::user_auth::UserAuthRepository::summary(&self.database, user_id)
                    .await?;
            view.role = credential.role;
            view.has_password = credential.has_password;
            view.credential_revision = credential.credential_revision;
        }
        Ok(view)
    }

    #[cfg(test)]
    pub async fn adjust_wallet(
        &self,
        user_id: i64,
        request: AdjustUserWalletRequest,
    ) -> Result<UserWalletAdjustmentView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .adjust_wallet_owned(MutationCommandActor::HistoricalFixture, user_id, request)
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub(crate) async fn adjust_wallet_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        request: AdjustUserWalletRequest,
    ) -> Result<UserWalletAdjustmentView, UserAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        await_cancellation_safe(async move {
            let result = service
                .adjust_wallet_owned(
                    MutationCommandActor::Verified(actor.clone()),
                    user_id,
                    request,
                )
                .await;
            if let Err(error) = &result {
                if let Some(failure) = user_command_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserWalletAdjust,
                            Some(user_id),
                            OperationPhase::Failed,
                            failure,
                        )
                        .await;
                }
            }
            result
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn adjust_wallet_owned(
        &self,
        actor: MutationCommandActor,
        user_id: i64,
        request: AdjustUserWalletRequest,
    ) -> Result<UserWalletAdjustmentView, UserAdminError> {
        let amount = ManagerAmountMicros::try_new(request.amount_micros)
            .map_err(|error| UserAdminError::InvalidInput(error.to_string()))?;
        let operation_id = parse_credit_operation_id(&request.operation_id)
            .map_err(|error| UserAdminError::InvalidInput(error.to_string()))?;
        let before = UserRepository::get(&self.database, user_id).await?;
        let input = UserWalletAdjustmentInput {
            user_id,
            operation_id,
            operation: request.operation,
            amount,
            reason: request.reason,
            created_at: chrono::Utc::now().timestamp_millis().max(0),
        };
        let write = match &actor {
            MutationCommandActor::Verified(actor) => {
                let root = self.operation_audit.prepare(
                    actor,
                    OperationKind::UserWalletAdjust,
                    OperationTarget::UserWallet {
                        user_id,
                        id: before.account_id,
                    },
                    AuditSummary::Wallet {
                        operation_id,
                        operation: input.operation,
                        requested_amount_picos: amount
                            .to_picos()
                            .map_err(UserRepositoryError::from)?,
                        amount_picos: 0,
                        currency: before.currency,
                    },
                    None,
                    OperationLinks::default(),
                )?;
                let audit =
                    cyder_database::operation_audit::DatabaseWalletAdjustmentAudit::new(root)
                        .map_err(
                            crate::service::operation_audit::OperationAuditServiceError::from,
                        )?;
                UserWalletRepository::adjust_audited(&self.database, input, audit).await?
            }
            #[cfg(test)]
            MutationCommandActor::HistoricalFixture => {
                cyder_database::user::AuditedUserWalletAdjustmentResult {
                    adjustment: UserWalletRepository::adjust(&self.database, input).await?,
                    committed_audit: None,
                }
            }
        };
        let result = write.adjustment;
        let saved = || UserAdminError::SavedCommand {
            user_id,
            resource: UserSavedResource::Wallet,
            id: result.receipt.credit_account_id,
            revision: result.receipt.balance_revision,
        };
        let synchronized = async {
            let account = UserRepository::get(&self.database, user_id).await?;
            self.publish_wallet(&account).await?;
            Ok::<_, UserAdminError>(account)
        }
        .await;
        if let Some(audit) = write.committed_audit {
            PreparedMutationAudit::Required(audit)
                .record_sync_with_service(&self.operation_audit, synchronized.is_ok())
                .await;
        }
        let wallet = UserView::from_snapshot(synchronized.map_err(|_| saved())?)
            .map_err(|_| saved())?
            .wallet;
        Ok(UserWalletAdjustmentView {
            operation_id: result.receipt.operation_id.to_string(),
            created: result.created,
            applied_delta_micros: picos_to_json_safe_micros(i128::from(
                result.receipt.applied_delta_picos,
            ))
            .map_err(|_| saved())?,
            resulting_available_amount_micros: picos_to_json_safe_micros(i128::from(
                result.receipt.resulting_available_amount_picos,
            ))
            .map_err(|_| saved())?,
            wallet,
        })
    }

    pub async fn get_plan(
        &self,
        user_id: i64,
    ) -> Result<Option<CreditReplenishmentPlanView>, UserAdminError> {
        let user = UserRepository::get(&self.database, user_id).await?;
        UserCreditReplenishmentRepository::load_by_account(&self.database, user.account_id)
            .await?
            .map(|plan| project_plan(&plan).map_err(UserAdminError::from))
            .transpose()
    }

    #[cfg(test)]
    pub async fn replace_plan(
        &self,
        user_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .replace_plan_owned(
                    MutationCommandActor::HistoricalFixture,
                    user_id,
                    expected_revision,
                    payload,
                )
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub(crate) async fn replace_plan_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        await_cancellation_safe(async move {
            let result = service
                .replace_plan_owned(
                    MutationCommandActor::Verified(actor.clone()),
                    user_id,
                    expected_revision,
                    payload,
                )
                .await;
            if let Err(error) = &result {
                if let Some(failure) = user_command_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserPlanReplace,
                            Some(user_id),
                            OperationPhase::Failed,
                            failure,
                        )
                        .await;
                }
            }
            result
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn replace_plan_owned(
        &self,
        actor: MutationCommandActor,
        user_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let user = UserRepository::get(&self.database, user_id).await?;
        let existing =
            UserCreditReplenishmentRepository::load_by_account(&self.database, user.account_id)
                .await?;
        let plan_id = existing
            .map(|plan| plan.id)
            .unwrap_or_else(|| self.database.id_generator().generate_id());
        let revision = expected_revision
            .checked_add(1)
            .ok_or(UserRepositoryError::RevisionConflict)?;
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            OperationKind::UserPlanReplace,
            OperationTarget::UserPlan {
                user_id,
                id: plan_id,
            },
            AuditSummary::Plan { is_enabled: true },
            Some(revision),
            OperationLinks::default(),
        )?;
        let result = super::audit::audited_repository_write!(
            audit,
            UserCreditReplenishmentRepository,
            replace,
            replace_audited,
            (
                &self.database,
                user.account_id,
                expected_revision,
                payload,
                self.timezone,
                chrono::Utc::now().timestamp_millis().max(0),
            )
        )?;
        let synchronized = async {
            let account = UserRepository::get(&self.database, user_id).await?;
            self.publish_wallet(&account).await
        }
        .await;
        audit
            .record_sync_with_service(&self.operation_audit, synchronized.is_ok())
            .await;
        let saved = || UserAdminError::SavedCommand {
            user_id,
            resource: UserSavedResource::Plan,
            id: result.plan.id,
            revision: result.plan.revision,
        };
        synchronized.map_err(|_| saved())?;
        project_plan(&result.plan).map_err(|_| saved())
    }

    #[cfg(test)]
    pub async fn disable_plan(
        &self,
        user_id: i64,
        expected_revision: i64,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .disable_plan_owned(
                    MutationCommandActor::HistoricalFixture,
                    user_id,
                    expected_revision,
                )
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub(crate) async fn disable_plan_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        expected_revision: i64,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        await_cancellation_safe(async move {
            let result = service
                .disable_plan_owned(
                    MutationCommandActor::Verified(actor.clone()),
                    user_id,
                    expected_revision,
                )
                .await;
            if let Err(error) = &result {
                if let Some(failure) = user_command_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserPlanDisable,
                            Some(user_id),
                            OperationPhase::Failed,
                            failure,
                        )
                        .await;
                }
            }
            result
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn disable_plan_owned(
        &self,
        actor: MutationCommandActor,
        user_id: i64,
        expected_revision: i64,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let user = UserRepository::get(&self.database, user_id).await?;
        let existing =
            UserCreditReplenishmentRepository::load_by_account(&self.database, user.account_id)
                .await?
                .ok_or(CreditReplenishmentRepositoryError::PlanNotFound(
                    user.account_id,
                ))?;
        let revision = expected_revision
            .checked_add(1)
            .ok_or(UserRepositoryError::RevisionConflict)?;
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            OperationKind::UserPlanDisable,
            OperationTarget::UserPlan {
                user_id,
                id: existing.id,
            },
            AuditSummary::Plan { is_enabled: false },
            Some(revision),
            OperationLinks::default(),
        )?;
        let plan = super::audit::audited_repository_write!(
            audit,
            UserCreditReplenishmentRepository,
            disable,
            disable_audited,
            (
                &self.database,
                user.account_id,
                expected_revision,
                chrono::Utc::now().timestamp_millis().max(0),
            )
        )?;
        // Disable has no runtime cache; its database schedule is authoritative.
        audit
            .record_sync_with_service(&self.operation_audit, true)
            .await;
        project_plan(&plan).map_err(|_| UserAdminError::SavedCommand {
            user_id,
            resource: UserSavedResource::Plan,
            id: plan.id,
            revision: plan.revision,
        })
    }

    pub async fn search_users(&self, search: UserSearch) -> Result<UserPage, UserAdminError> {
        let page = UserRepository::search(&self.database, search).await?;
        let mut items = page
            .users
            .into_iter()
            .map(UserView::from_snapshot)
            .collect::<Result<Vec<_>, _>>()?;
        #[cfg(not(test))]
        for item in &mut items {
            let credential =
                cyder_database::user_auth::UserAuthRepository::summary(&self.database, item.id)
                    .await?;
            item.role = credential.role;
            item.has_password = credential.has_password;
            item.credential_revision = credential.credential_revision;
        }
        Ok(UserPage {
            items,
            total: page.total,
        })
    }

    #[cfg(test)]
    pub async fn update_user(
        &self,
        user_id: i64,
        request: UpdateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .update_user_owned(MutationCommandActor::HistoricalFixture, user_id, request)
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub(crate) async fn update_user_audited(
        &self,
        actor: &VerifiedOperationActor,
        user_id: i64,
        request: UpdateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(async move {
            let outcome = service
                .update_user_owned(
                    MutationCommandActor::Verified(actor.clone()),
                    user_id,
                    request,
                )
                .await;
            if let Err(error) = &outcome {
                if let Some(result) = user_command_failure(error) {
                    service
                        .operation_audit
                        .record_command_failure(
                            &actor,
                            OperationKind::UserUpdate,
                            Some(user_id),
                            OperationPhase::Failed,
                            result,
                        )
                        .await;
                }
            }
            outcome
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn update_user_owned(
        &self,
        actor: MutationCommandActor,
        user_id: i64,
        request: UpdateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        let previous = UserRepository::get(&self.database, user_id).await?;
        let prior_limits = previous.admission_policy.governance();
        let expected_revision = request.expected_revision;
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let draft = UserUpdateDraft {
            nickname: request.nickname,
            is_enabled: request.is_enabled,
            rate_limit_rpm: request.rate_limit_rpm,
            max_concurrent_requests: request.max_concurrent_requests,
            expected_policy_revision: request.expected_policy_revision,
        };
        let plan = previous
            .user
            .plan_update(expected_revision, now, draft.identity())
            .map_err(|error| {
                if error == cyder_domain::user::UserError::RevisionConflict {
                    UserRepositoryError::RevisionConflict
                } else {
                    UserRepositoryError::InvalidUser(error)
                }
            })?;
        let target_revision = match plan {
            cyder_domain::user::UserMutationPlan::Noop => previous.user.revision(),
            cyder_domain::user::UserMutationPlan::Update { next, .. } => next.revision(),
        };
        let audit = actor.prepare_with_service(
            &self.operation_audit,
            OperationKind::UserUpdate,
            OperationTarget::User { id: user_id },
            AuditSummary::User {
                is_enabled: Some(request.is_enabled),
                role: None,
                limits_changed: prior_limits.rate_limit_rpm() != request.rate_limit_rpm
                    || prior_limits.max_concurrent_requests() != request.max_concurrent_requests,
                credential_revision: None,
            },
            Some(target_revision),
            OperationLinks::default(),
        )?;
        let updated = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                self.governance
                    .update_user_audited(user_id, expected_revision, now, draft, evidence.clone())
                    .await
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                self.governance
                    .update_user(user_id, expected_revision, now, draft)
                    .await
            }
        };
        let updated = match updated {
            Ok(result) => result,
            Err(UserPolicyUpdateError::CommittedButUnpublished { revision, .. }) => {
                audit
                    .record_sync_with_service(&self.operation_audit, false)
                    .await;
                return Err(UserAdminError::SavedUser {
                    user_id,
                    revision: revision.user_revision(),
                });
            }
            Err(error) => return Err(error.into()),
        };
        let revision = updated.user.revision();
        // A NOOP has no durable operation; keep the existing read/publication path.
        let changed = updated.changed;
        if !changed {
            let snapshot = UserRepository::get(&self.database, user_id).await?;
            self.publish_wallet(&snapshot).await?;
            return self.get_user(user_id).await;
        }
        let synchronized = async {
            let snapshot = UserRepository::get(&self.database, user_id).await?;
            self.publish_wallet(&snapshot).await
        }
        .await;
        if changed {
            audit
                .record_sync_with_service(&self.operation_audit, synchronized.is_ok())
                .await;
        }
        synchronized.map_err(|_| UserAdminError::SavedUser { user_id, revision })?;
        self.get_user(user_id)
            .await
            .map_err(|_| UserAdminError::SavedUser { user_id, revision })
    }

    pub async fn list_keys(
        &self,
        user_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<UserKeyPage, UserAdminError> {
        UserRepository::get(&self.database, user_id).await?;
        let page = UserKeyRepository::list_for_user(&self.database, user_id, limit, offset).await?;
        Ok(UserKeyPage {
            items: page
                .keys
                .into_iter()
                .map(|key| self.key_view(key))
                .collect(),
            total: page.total,
        })
    }

    pub async fn get_key(&self, user_id: i64, key_id: i64) -> Result<UserKeyView, UserAdminError> {
        Ok(self.key_view(UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?))
    }

    /// Resolve a legacy Key deep link without exposing a global Key management surface.
    pub async fn get_key_owner(&self, key_id: i64) -> Result<i64, UserAdminError> {
        Ok(UserKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .user_id)
    }

    pub async fn get_key_detail(
        &self,
        user_id: i64,
        key_id: i64,
    ) -> Result<UserKeyDetail, UserAdminError> {
        let key = self.get_key(user_id, key_id).await?;
        Ok(UserKeyDetail { key })
    }

    #[cfg(test)]
    pub async fn update_key(
        &self,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        self.update_key_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            request,
        )
        .await
    }

    pub(crate) async fn update_key_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        self.update_key_with_source(
            KeyCommandSource::Management {
                actor,
                kind: OperationKind::UserKeyUpdate,
            },
            user_id,
            key_id,
            request,
        )
        .await
    }

    async fn update_key_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        let service = self.clone();
        self.run_key_command(source.clone(), Some(key_id), async move {
            service
                .update_key_owned(source, user_id, key_id, request)
                .await
        })
        .await
    }

    async fn update_key_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        let key = self
            .key_commands()
            .update_metadata_with_source(
                source,
                user_id,
                key_id,
                UpdateUserKeyInput {
                    expected_revision: request.expected_revision,
                    name: request.name,
                    description: request.description,
                    is_enabled: request.is_enabled,
                    expires_at: request.expires_at,
                    updated_at: chrono::Utc::now().timestamp_millis().max(0),
                },
            )
            .await?;
        Ok(UserKeyDetail {
            key: self.key_view(key),
        })
    }

    #[cfg(test)]
    pub async fn issue_key(
        &self,
        user_id: i64,
        request: CreateUserKeyRequest,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.issue_key_with_source(KeyCommandSource::HistoricalFixture, user_id, request)
            .await
    }

    pub(crate) async fn issue_key_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        request: CreateUserKeyRequest,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.issue_key_with_source(
            KeyCommandSource::Management {
                actor,
                kind: OperationKind::UserKeyCreate,
            },
            user_id,
            request,
        )
        .await
    }

    async fn issue_key_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        request: CreateUserKeyRequest,
    ) -> Result<UserKeyIssued, UserAdminError> {
        let service = self.clone();
        self.run_key_command(source.clone(), None, async move {
            service.issue_key_owned(source, user_id, request).await
        })
        .await
    }

    async fn issue_key_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        request: CreateUserKeyRequest,
    ) -> Result<UserKeyIssued, UserAdminError> {
        let secret = SensitiveSecret::new(generate_api_key_secret());
        let id = crate::service::id_generator::generate_id();
        let encrypted = if self.secret_encryption.downstream_mode() == DownstreamSecretMode::OneTime
        {
            None
        } else {
            Some(
                self.secret_encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(id), &secret)
                    .map_err(|_| UserAdminError::SecretProtection)?,
            )
        };
        let issuance = ApiKeyIssuance::new(
            id,
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let key = self
            .key_commands()
            .issue_with_source(
                source,
                CreateUserKeyInput {
                    user_id,
                    name: request.name,
                    description: request.description,
                    is_enabled: request.is_enabled,
                    expires_at: request.expires_at,
                    created_at: chrono::Utc::now().timestamp_millis().max(0),
                },
                &issuance,
            )
            .await?;
        Ok(UserKeyIssued {
            key: self.key_view(key),
            api_key: secret.to_unprotected_string(),
        })
    }

    #[cfg(test)]
    pub async fn revoke_key(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        self.revoke_key_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            expected_revision,
        )
        .await
    }

    pub(crate) async fn revoke_key_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        self.revoke_key_with_source(
            KeyCommandSource::Management {
                actor,
                kind: OperationKind::UserKeyRevoke,
            },
            user_id,
            key_id,
            expected_revision,
        )
        .await
    }

    async fn revoke_key_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        let service = self.clone();
        self.run_key_command(source.clone(), Some(key_id), async move {
            service
                .revoke_key_owned(source, user_id, key_id, expected_revision)
                .await
        })
        .await
    }

    #[cfg(test)]
    pub async fn rotate_key(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.rotate_key_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            expected_revision,
        )
        .await
    }

    pub(crate) async fn rotate_key_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.rotate_key_with_source(
            KeyCommandSource::Management {
                actor,
                kind: OperationKind::UserKeyRotate,
            },
            user_id,
            key_id,
            expected_revision,
        )
        .await
    }

    async fn rotate_key_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.replace_key_secret_with_source(
            source,
            user_id,
            key_id,
            expected_revision,
            generate_api_key_secret(),
        )
        .await
    }

    #[cfg(test)]
    pub async fn replace_key_secret(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        api_key: String,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.replace_key_secret_with_source(
            KeyCommandSource::HistoricalFixture,
            user_id,
            key_id,
            expected_revision,
            api_key,
        )
        .await
    }

    pub(crate) async fn replace_key_secret_audited(
        &self,
        actor: VerifiedOperationActor,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        api_key: String,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.replace_key_secret_with_source(
            KeyCommandSource::Management {
                actor,
                kind: OperationKind::UserKeySecretReplace,
            },
            user_id,
            key_id,
            expected_revision,
            api_key,
        )
        .await
    }

    async fn replace_key_secret_with_source(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        api_key: String,
    ) -> Result<UserKeyIssued, UserAdminError> {
        let service = self.clone();
        self.run_key_command(source.clone(), Some(key_id), async move {
            service
                .replace_key_secret_owned(
                    source,
                    user_id,
                    key_id,
                    expected_revision,
                    SensitiveSecret::new(api_key),
                )
                .await
        })
        .await
    }

    async fn replace_key_secret_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        secret: SensitiveSecret,
    ) -> Result<UserKeyIssued, UserAdminError> {
        if secret.expose().is_empty() {
            return Err(UserAdminError::InvalidInput(
                "API Key secret must not be empty".into(),
            ));
        }
        let credential_id = crate::service::id_generator::generate_id();
        let encrypted = if self.secret_encryption.downstream_mode() == DownstreamSecretMode::OneTime
        {
            None
        } else {
            Some(
                self.secret_encryption
                    .encrypt_current(SecretDomain::DownstreamApiKey(key_id), &secret)
                    .map_err(|_| UserAdminError::SecretProtection)?,
            )
        };
        let issuance = ApiKeyIssuance::new(
            credential_id,
            secret.expose(),
            encrypted.as_ref().map(EncryptedSecret::to_stored_envelope),
        );
        let key = self
            .key_commands()
            .replace_credential_with_source(
                source,
                user_id,
                key_id,
                expected_revision,
                &issuance,
                chrono::Utc::now().timestamp_millis().max(0),
            )
            .await?;
        Ok(UserKeyIssued {
            key: self.key_view(key),
            api_key: secret.to_unprotected_string(),
        })
    }

    #[cfg(test)]
    pub async fn reveal_key(
        &self,
        user_id: i64,
        key_id: i64,
    ) -> Result<UserKeyIssued, UserAdminError> {
        let key = UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let view = self.key_view(key);
        if !view.can_reveal {
            return Err(UserAdminError::SecretUnavailable);
        }
        let stored = ApiKeyRepository::get_stored_secret(&self.database, key_id).await?;
        let encrypted = EncryptedSecret::from_stored_envelope(stored.envelope)
            .map_err(|_| UserAdminError::SecretUnavailable)?;
        let secret = self
            .secret_encryption
            .decrypt_current(SecretDomain::DownstreamApiKey(key_id), &encrypted)
            .map_err(|_| UserAdminError::SecretUnavailable)?;
        Ok(UserKeyIssued {
            key: view,
            api_key: secret.to_unprotected_string(),
        })
    }

    pub(crate) async fn reveal_key_audited(
        &self,
        actor: &VerifiedOperationActor,
        user_id: i64,
        key_id: i64,
    ) -> Result<
        crate::service::operation_audit::sensitive_access::SensitiveAccess<UserKeyIssued>,
        UserAdminError,
    > {
        let key = UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let view = self.key_view(key);
        if !view.can_reveal {
            return Err(UserAdminError::SecretUnavailable);
        }
        let guard = self
            .operation_audit
            .start_sensitive_access(
                actor,
                OperationKind::UserKeyReveal,
                OperationTarget::UserKey {
                    user_id,
                    id: key_id,
                },
                // Access identifies the stable owned Key; its separately
                // loaded current credential can advance after metadata read.
                None,
                OperationLinks::default(),
            )
            .await?;
        let read = async {
            let stored = ApiKeyRepository::get_stored_secret(&self.database, key_id).await?;
            let encrypted = EncryptedSecret::from_stored_envelope(stored.envelope)
                .map_err(|_| UserAdminError::SecretUnavailable)?;
            self.secret_encryption
                .decrypt_current(SecretDomain::DownstreamApiKey(key_id), &encrypted)
                .map_err(|_| UserAdminError::SecretUnavailable)
        }
        .await;
        match read {
            Ok(secret) => Ok(
                crate::service::operation_audit::sensitive_access::SensitiveAccess {
                    value: UserKeyIssued {
                        key: view,
                        api_key: secret.to_unprotected_string(),
                    },
                    guard,
                },
            ),
            Err(error) => {
                guard
                    .interrupt(cyder_domain::operation_audit::OperationResult::TransportFailed)
                    .await;
                Err(error)
            }
        }
    }

    async fn run_key_command<T, F>(
        &self,
        source: KeyCommandSource,
        requested_id: Option<i64>,
        future: F,
    ) -> Result<T, UserAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, UserAdminError>> + Send + 'static,
    {
        if let KeyCommandSource::Management { actor, .. } = &source {
            actor.mark_command_started();
        }
        let audit = Arc::clone(&self.operation_audit);
        await_cancellation_safe(async move {
            let result = future.await;
            if let (KeyCommandSource::Management { actor, kind }, Err(error)) = (&source, &result) {
                if let Some(failure) = user_command_failure(error) {
                    audit
                        .record_command_failure(
                            actor,
                            *kind,
                            requested_id,
                            OperationPhase::Failed,
                            failure,
                        )
                        .await;
                }
            }
            result
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn revoke_key_owned(
        &self,
        source: KeyCommandSource,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        self.key_commands()
            .revoke_with_source(
                source,
                user_id,
                key_id,
                expected_revision,
                chrono::Utc::now().timestamp_millis().max(0),
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[cfg(test)]
#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

#[cfg(test)]
mod tests {

    use super::*;
    use crate::config::SecretEncryptionConfig;
    use crate::service::runtime::credit::MemoryCreditRuntimeStore;
    use baseline::accounting::snapshot::rows;
    use cyder_database::TestDatabase;
    use cyder_domain::credit::{CreditReplenishmentInterval, CreditReplenishmentMode};
    use std::sync::Arc;

    #[test]
    fn user_payloads_reject_retired_key_wallet_and_username_mutations() {
        assert!(serde_json::from_value::<CreateUserRequest>(serde_json::json!({
            "username":"alice","nickname":"Alice","currency_code":"USD","opening_balance_micros":0,
            "credit_account":{}
        })).is_err());
        assert!(
            serde_json::from_value::<UpdateUserRequest>(serde_json::json!({
                "expected_revision":0,"nickname":"Alice","is_enabled":true,
                "rate_limit_rpm":null,"max_concurrent_requests":null,"username":"other"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<CreateUserKeyRequest>(serde_json::json!({
                "name":"key","is_enabled":true,
                "rate_limit_rpm":10
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<CreateUserKeyRequest>(serde_json::json!({
                "name":"key","is_enabled":true,"default_action":"ALLOW"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<UpdateUserKeyRequest>(serde_json::json!({
                "expected_revision":1,"name":"key","is_enabled":true,"acl_rules":[]
            }))
            .is_err()
        );
    }

    #[tokio::test]
    async fn user_foundation_manager_owner_creates_users_and_shared_keys() {
        let database =
            TestDatabase::new_sqlite_default("user-foundation-admin-service.sqlite").await;
        baseline::seed(&database).await;
        assert!(transition::apply(&database, false).unwrap());
        transition::upgrade_current_for_key_tests(&database).await;
        transition::install_current_key_policy_for_test(&database, 100).await;
        let runtime = database.runtime();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
        let catalog_for_test = Arc::clone(&catalog);
        let governance = Arc::new(UserGovernanceService::new_memory(Arc::clone(&runtime)));
        let secrets = Arc::new(SecretEncryptionService::from_config(
            &SecretEncryptionConfig::default(),
        ));
        let credit_runtime = Arc::new(CreditRuntimeService::new(
            Arc::clone(&runtime),
            Arc::new(MemoryCreditRuntimeStore::default()),
        ));
        let operation_audit = Arc::new(OperationAuditService::new(Arc::clone(&runtime)));
        let service = UserAdminService::new(
            runtime,
            catalog,
            governance,
            credit_runtime,
            secrets,
            chrono_tz::UTC,
            operation_audit,
        );
        let created = service
            .create_user(CreateUserRequest {
                username: "new_manager_user".into(),
                nickname: "New Manager User".into(),
                currency_code: AccountCurrency::Usd,
                opening_balance_micros: 250,
            })
            .await
            .unwrap();
        assert_eq!(created.wallet.available_amount_micros, 250);
        assert_eq!(
            service.get_user(created.id).await.unwrap().username,
            created.username
        );
        let page = service
            .search_users(UserSearch {
                name: Some("new_manager".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        let plan = service
            .replace_plan(
                created.id,
                0,
                CreditReplenishmentPlanPayload {
                    mode: CreditReplenishmentMode::FixedGrant,
                    interval: CreditReplenishmentInterval::Daily,
                    grant_amount_micros: Some(10),
                    cap_amount_micros: Some(1_000),
                    target_amount_micros: None,
                },
            )
            .await
            .unwrap();
        assert!(plan.enabled);
        assert_eq!(
            service.get_plan(created.id).await.unwrap().unwrap().id,
            plan.id
        );
        let operation = AdjustUserWalletRequest {
            operation_id: "018f4f52-b6a1-7b5d-b5a1-010203040699".into(),
            operation: CreditAdjustmentOperation::Add,
            amount_micros: 5,
            reason: "User wallet adjustment".into(),
        };
        let first_adjustment = service
            .adjust_wallet(created.id, operation.clone())
            .await
            .unwrap();
        assert!(first_adjustment.created);
        assert_eq!(first_adjustment.applied_delta_micros, 5);
        assert!(
            !service
                .adjust_wallet(created.id, operation.clone())
                .await
                .unwrap()
                .created
        );
        let other_user = rows(
            &database,
            "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=50",
        )[0]
        .parse::<i64>()
        .unwrap();
        assert!(service.adjust_wallet(other_user, operation).await.is_err());
        let balance_after_enable = service
            .get_user(created.id)
            .await
            .unwrap()
            .wallet
            .available_amount_micros;
        let disabled = service
            .update_user(
                created.id,
                UpdateUserRequest {
                    expected_policy_revision: created.policy_revision,
                    expected_revision: created.revision,
                    nickname: "Changed Nickname".into(),
                    is_enabled: false,
                    rate_limit_rpm: Some(3),
                    max_concurrent_requests: Some(2),
                },
            )
            .await
            .unwrap();
        assert!(!disabled.is_enabled);
        let enabled = service
            .update_user(
                created.id,
                UpdateUserRequest {
                    expected_policy_revision: disabled.policy_revision,
                    expected_revision: disabled.revision,
                    nickname: disabled.nickname.clone(),
                    is_enabled: true,
                    rate_limit_rpm: Some(3),
                    max_concurrent_requests: Some(2),
                },
            )
            .await
            .unwrap();
        assert!(enabled.is_enabled);
        assert_eq!(enabled.wallet.available_amount_micros, balance_after_enable);
        let first = service
            .issue_key(
                created.id,
                CreateUserKeyRequest {
                    name: "first".into(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        let second = service
            .issue_key(
                created.id,
                CreateUserKeyRequest {
                    name: "second".into(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        assert_ne!(first.api_key, second.api_key);
        assert_eq!(first.key.user_id, created.id);
        let keys = service.list_keys(created.id, 10, 0).await.unwrap();
        assert_eq!(keys.total, 2);
        assert!(keys.items.iter().any(|key| key.id == first.key.id));
        assert!(service.get_key(created.id + 1, first.key.id).await.is_err());
        let updated = service
            .update_key(
                created.id,
                first.key.id,
                UpdateUserKeyRequest {
                    expected_revision: first.key.revision,
                    name: "first_changed".into(),
                    description: Some("managed under User".into()),
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.key.name, "first_changed");
        assert!(
            cyder_database::user_group::UserGroupRepository::membership(&database, created.id)
                .await
                .unwrap()
                .group_ids
                .is_empty(),
            "Key metadata does not grant model access"
        );
        assert_eq!(updated.key.revision, first.key.revision + 1);
        assert_eq!(
            catalog_for_test.drain_api_key_snapshot_fence_order_for_test(),
            [first.key.id]
        );
        let key_hash = ApiKeyRepository::get_by_id(&database, first.key.id)
            .await
            .unwrap()
            .api_key_hash;
        assert_eq!(
            catalog_for_test
                .api_key_snapshot_trust_state_for_test(&key_hash)
                .await,
            "trusted"
        );
        assert!(matches!(
            service
                .update_key(
                    created.id,
                    first.key.id,
                    UpdateUserKeyRequest {
                        expected_revision: first.key.revision,
                        name: "stale_update".into(),
                        description: None,
                        is_enabled: true,
                        expires_at: None,
                    },
                )
                .await,
            Err(UserAdminError::Repository(
                UserRepositoryError::RevisionConflict
            ))
        ));
        assert!(
            catalog_for_test
                .drain_api_key_snapshot_fence_order_for_test()
                .is_empty(),
            "stale revision is rejected before a publication fence starts"
        );
        assert_eq!(
            catalog_for_test
                .api_key_snapshot_trust_state_for_test(&key_hash)
                .await,
            "trusted"
        );
        let rotated = service
            .rotate_key(created.id, first.key.id, updated.key.revision)
            .await
            .unwrap();
        assert_ne!(rotated.api_key, first.api_key);
        assert_eq!(rotated.key.revision, updated.key.revision + 1);
        assert!(
            service
                .rotate_key(created.id + 1, first.key.id, rotated.key.revision)
                .await
                .is_err()
        );
        service
            .revoke_key(created.id, first.key.id, rotated.key.revision)
            .await
            .unwrap();
        assert_eq!(service.list_keys(created.id, 10, 0).await.unwrap().total, 1);
        assert_eq!(
            service
                .get_user(created.id)
                .await
                .unwrap()
                .wallet
                .account_id,
            created.wallet.account_id
        );
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn user_foundation_recoverable_key_reveal_tracks_current_credential() {
        let database =
            TestDatabase::new_sqlite_default("user-foundation-recoverable-key.sqlite").await;
        baseline::seed(&database).await;
        assert!(transition::apply(&database, false).unwrap());
        transition::upgrade_current_for_key_tests(&database).await;
        transition::install_current_key_policy_for_test(&database, 100).await;
        let runtime = database.runtime();
        let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
        let governance = Arc::new(UserGovernanceService::new_memory(Arc::clone(&runtime)));
        let config: SecretEncryptionConfig = serde_yaml::from_str(
            "downstream_mode: recoverable\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
        ).unwrap();
        let secrets = Arc::new(SecretEncryptionService::from_config(&config));
        let credit_runtime = Arc::new(CreditRuntimeService::new(
            Arc::clone(&runtime),
            Arc::new(MemoryCreditRuntimeStore::default()),
        ));
        let operation_audit = Arc::new(OperationAuditService::new(Arc::clone(&runtime)));
        let service = UserAdminService::new(
            runtime,
            catalog,
            governance,
            credit_runtime,
            secrets,
            chrono_tz::UTC,
            operation_audit,
        );
        let user = service
            .create_user(CreateUserRequest {
                username: "recoverable_user".into(),
                nickname: "Recoverable".into(),
                currency_code: AccountCurrency::Usd,
                opening_balance_micros: 0,
            })
            .await
            .unwrap();
        let first = service
            .issue_key(
                user.id,
                CreateUserKeyRequest {
                    name: "recoverable".into(),
                    description: None,
                    is_enabled: true,
                    expires_at: None,
                },
            )
            .await
            .unwrap();
        assert!(first.key.can_reveal);
        assert_eq!(
            service
                .reveal_key(user.id, first.key.id)
                .await
                .unwrap()
                .api_key,
            first.api_key
        );
        assert!(service.reveal_key(user.id + 1, first.key.id).await.is_err());
        let rotated = service
            .rotate_key(user.id, first.key.id, first.key.revision)
            .await
            .unwrap();
        assert!(rotated.key.can_reveal);
        assert_ne!(rotated.api_key, first.api_key);
        assert_eq!(
            service
                .reveal_key(user.id, first.key.id)
                .await
                .unwrap()
                .api_key,
            rotated.api_key
        );
        let stored = rows(
            &database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_credential WHERE api_key_id={} AND revoked_at IS NOT NULL",
                first.key.id,
            ),
        );
        assert_eq!(stored, vec!["1"]);
        database.runtime().close_and_drain().await;
    }
}

#[cfg(test)]
mod audit_tests;

fn user_repository_failure(error: &UserRepositoryError) -> Option<OperationResult> {
    use UserRepositoryError as R;
    match error {
        R::NotFound(_) => Some(OperationResult::NotFound),
        R::RevisionConflict
        | R::UsernameConflict
        | R::Admission(cyder_database::user_admission_policy::UserAdmissionPolicyRepositoryError::RevisionConflict)
        | R::InvalidUser(cyder_domain::user::UserError::RevisionConflict) => {
            Some(OperationResult::Conflict)
        }
        R::InvalidUser(
            cyder_domain::user::UserError::AdminCannotBeDisabled
            | cyder_domain::user::UserError::AdministratorTarget,
        ) => Some(OperationResult::Forbidden),
        R::AdjustmentConflict | R::KeyConflict | R::KeyLimitExceeded { .. } => {
            Some(OperationResult::Conflict)
        }
        R::InvalidUser(_) | R::InvalidAmount(_) | R::InvalidLedger(_) | R::InvalidKey(_) => {
            Some(OperationResult::InvalidInput)
        }
        R::Admission(cyder_database::user_admission_policy::UserAdmissionPolicyRepositoryError::Invalid(_)) => Some(OperationResult::InvalidInput),
        R::Admission(cyder_database::user_admission_policy::UserAdmissionPolicyRepositoryError::Runtime(error)) => super::audit::persistence_failure(error),
        R::Runtime(error) => super::audit::persistence_failure(error),
        _ => Some(OperationResult::StorageUnavailable),
    }
}

fn user_command_failure(error: &UserAdminError) -> Option<OperationResult> {
    match error {
        UserAdminError::Persistence(error) => super::audit::persistence_failure(error),
        UserAdminError::Repository(error)
        | UserAdminError::Policy(UserPolicyUpdateError::Repository(error)) => {
            user_repository_failure(error)
        }
        UserAdminError::Replenishment(error)
        | UserAdminError::Policy(UserPolicyUpdateError::Replenishment(error)) => match error {
            CreditReplenishmentRepositoryError::AccountNotFound(_)
            | CreditReplenishmentRepositoryError::PlanNotFound(_)
            | CreditReplenishmentRepositoryError::PlanIdNotFound(_) => {
                Some(OperationResult::NotFound)
            }
            CreditReplenishmentRepositoryError::Persistence(error) => {
                super::audit::persistence_failure(error)
            }
            CreditReplenishmentRepositoryError::User(error) => user_repository_failure(error),
            CreditReplenishmentRepositoryError::RevisionConflict { .. }
            | CreditReplenishmentRepositoryError::AlreadyDisabled => {
                Some(OperationResult::Conflict)
            }
            CreditReplenishmentRepositoryError::Validation(_)
            | CreditReplenishmentRepositoryError::Amount(_)
            | CreditReplenishmentRepositoryError::Schedule(_) => {
                Some(OperationResult::InvalidInput)
            }
            _ => Some(OperationResult::StorageUnavailable),
        },
        UserAdminError::AuditUnavailable(_) | UserAdminError::SecretProtection => {
            Some(OperationResult::StorageUnavailable)
        }
        UserAdminError::SavedUser { .. }
        | UserAdminError::SavedCommand { .. }
        | UserAdminError::Policy(UserPolicyUpdateError::CommittedButUnpublished { .. })
        | UserAdminError::CommittedButUnpublished { .. }
        | UserAdminError::MutationTask => None,
        _ => Some(OperationResult::InvalidInput),
    }
}
