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
    api_key::{ApiKeyAclRule, ApiKeyAclRuleInput},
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
    },
};

use super::await_cancellation_safe;
use super::credit_account::{CreditReplenishmentPlanView, project_plan};

#[derive(Debug, Error)]
pub enum UserAdminError {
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
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub acl_rules: Vec<ApiKeyAclRuleInput>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserKeyRequest {
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub default_action: Action,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub acl_rules: Vec<ApiKeyAclRuleInput>,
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
            rate_limit_rpm: state.rate_limit_rpm,
            max_concurrent_requests: state.max_concurrent_requests,
            revision: state.revision,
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
    pub default_action: String,
    pub revision: i64,
    pub credential_id: i64,
    pub key_prefix: String,
    pub key_last4: String,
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
    pub acl_rules: Vec<ApiKeyAclRule>,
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
    #[cfg(not(test))]
    auth: Arc<crate::service::auth::AuthService>,
}

impl UserAdminService {
    #[cfg(not(test))]
    pub fn default_currency(&self) -> AccountCurrency {
        self.auth.default_currency()
    }

    #[cfg(not(test))]
    pub async fn reset_login_user_password(
        &self,
        user_id: i64,
        expected_credential_revision: i64,
    ) -> Result<UserPasswordResetResponse, UserAdminError> {
        let issued = self
            .auth
            .reset_user_password(crate::service::auth::ResetUserPassword {
                user_id,
                expected_credential_revision,
            })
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
        request: crate::service::auth::CreateLoginUser,
    ) -> Result<UserCreatedResponse, UserAdminError> {
        let issued = self.auth.create_user(request).await?;
        let snapshot = UserRepository::get(&self.database, issued.user_id).await?;
        self.publish_wallet(&snapshot).await?;
        let user = self.get_user(issued.user_id).await?;
        Ok(UserCreatedResponse {
            user,
            password: issued.password.expose().to_owned(),
        })
    }

    pub fn new(
        database: Arc<DatabaseRuntime>,
        catalog: Arc<CatalogService>,
        governance: Arc<UserGovernanceService>,
        credit_runtime: Arc<CreditRuntimeService>,
        secret_encryption: Arc<SecretEncryptionService>,
        timezone: chrono_tz::Tz,
        #[cfg(not(test))] auth: Arc<crate::service::auth::AuthService>,
    ) -> Self {
        Self {
            database,
            catalog,
            governance,
            credit_runtime,
            secret_encryption,
            timezone,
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
            default_action: key.default_action,
            revision: key.revision,
            credential_id: key.credential_id,
            key_prefix: key.key_prefix,
            key_last4: key.key_last4,
            is_enabled: key.is_enabled,
            expires_at: key.expires_at,
            can_reveal: self.secret_encryption.can_reveal(
                key.secret_tuple_complete,
                key.secret_key_fingerprint.as_deref(),
            ),
        }
    }

    async fn publish_key_change(
        &self,
        user_id: i64,
        key_id: i64,
        old_hash: Option<&str>,
    ) -> Result<(), UserAdminError> {
        if let Some(hash) = old_hash {
            self.catalog
                .invalidate_api_key_hash(hash)
                .await
                .map_err(|error| UserAdminError::CommittedButUnpublished {
                    user_id,
                    cause: format!(
                        "Key {key_id} old credential cache invalidation failed: {error}"
                    ),
                })?;
        }
        self.catalog
            .invalidate_api_key_id(key_id)
            .await
            .map_err(|error| UserAdminError::CommittedButUnpublished {
                user_id,
                cause: format!("Key {key_id} catalog publication failed: {error}"),
            })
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

    pub async fn adjust_wallet(
        &self,
        user_id: i64,
        request: AdjustUserWalletRequest,
    ) -> Result<UserWalletAdjustmentView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.adjust_wallet_owned(user_id, request).await })
            .await
            .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn adjust_wallet_owned(
        &self,
        user_id: i64,
        request: AdjustUserWalletRequest,
    ) -> Result<UserWalletAdjustmentView, UserAdminError> {
        let amount = ManagerAmountMicros::try_new(request.amount_micros)
            .map_err(|error| UserAdminError::InvalidInput(error.to_string()))?;
        let operation_id = parse_credit_operation_id(&request.operation_id)
            .map_err(|error| UserAdminError::InvalidInput(error.to_string()))?;
        let result = UserWalletRepository::adjust(
            &self.database,
            UserWalletAdjustmentInput {
                user_id,
                operation_id,
                operation: request.operation,
                amount,
                reason: request.reason,
                created_at: chrono::Utc::now().timestamp_millis().max(0),
            },
        )
        .await?;
        let account = UserRepository::get(&self.database, user_id).await?;
        self.publish_wallet(&account).await?;
        let wallet = UserView::from_snapshot(account)?.wallet;
        Ok(UserWalletAdjustmentView {
            operation_id: result.receipt.operation_id.to_string(),
            created: result.created,
            applied_delta_micros: picos_to_json_safe_micros(i128::from(
                result.receipt.applied_delta_picos,
            ))?,
            resulting_available_amount_micros: picos_to_json_safe_micros(i128::from(
                result.receipt.resulting_available_amount_picos,
            ))?,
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

    pub async fn replace_plan(
        &self,
        user_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .replace_plan_owned(user_id, expected_revision, payload)
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn replace_plan_owned(
        &self,
        user_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let user = UserRepository::get(&self.database, user_id).await?;
        let result = UserCreditReplenishmentRepository::replace(
            &self.database,
            user.account_id,
            expected_revision,
            payload,
            self.timezone,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await?;
        self.publish_wallet(&UserRepository::get(&self.database, user_id).await?)
            .await?;
        Ok(project_plan(&result.plan)?)
    }

    pub async fn disable_plan(
        &self,
        user_id: i64,
        expected_revision: i64,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service.disable_plan_owned(user_id, expected_revision).await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn disable_plan_owned(
        &self,
        user_id: i64,
        expected_revision: i64,
    ) -> Result<CreditReplenishmentPlanView, UserAdminError> {
        let user = UserRepository::get(&self.database, user_id).await?;
        let plan = UserCreditReplenishmentRepository::disable(
            &self.database,
            user.account_id,
            expected_revision,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await?;
        Ok(project_plan(&plan)?)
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

    pub async fn update_user(
        &self,
        user_id: i64,
        request: UpdateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.update_user_owned(user_id, request).await })
            .await
            .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn update_user_owned(
        &self,
        user_id: i64,
        request: UpdateUserRequest,
    ) -> Result<UserView, UserAdminError> {
        self.governance
            .update_user(
                user_id,
                request.expected_revision,
                chrono::Utc::now().timestamp_millis().max(0),
                UserUpdateDraft {
                    nickname: request.nickname,
                    is_enabled: request.is_enabled,
                    rate_limit_rpm: request.rate_limit_rpm,
                    max_concurrent_requests: request.max_concurrent_requests,
                },
            )
            .await?;
        let snapshot = UserRepository::get(&self.database, user_id).await?;
        self.publish_wallet(&snapshot).await?;
        self.get_user(user_id).await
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
        let acl_rules = ApiKeyRepository::load_acl_rules(&self.database, key_id).await?;
        Ok(UserKeyDetail { key, acl_rules })
    }

    pub async fn update_key(
        &self,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(
            async move { service.update_key_owned(user_id, key_id, request).await },
        )
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn update_key_owned(
        &self,
        user_id: i64,
        key_id: i64,
        request: UpdateUserKeyRequest,
    ) -> Result<UserKeyDetail, UserAdminError> {
        let _lifecycle_acl_guard = self.catalog.begin_lifecycle_acl_coordination().await;
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let existing = ApiKeyRepository::get_by_id(&self.database, key_id).await?;
        let fence = self
            .catalog
            .begin_api_key_acl_mutation(key_id, &existing.api_key_hash)
            .await;
        let updated_at = chrono::Utc::now().timestamp_millis().max(0);
        let update_result = UserKeyRepository::update_metadata_for_user(
            &self.database,
            user_id,
            key_id,
            UpdateUserKeyInput {
                expected_revision: request.expected_revision,
                name: request.name,
                description: request.description,
                default_action: request.default_action,
                is_enabled: request.is_enabled,
                expires_at: request.expires_at,
                acl_rules: request.acl_rules,
                updated_at,
            },
        )
        .await;
        if let Err(error) = update_result {
            if let Err(sync_error) = self
                .catalog
                .finish_api_key_acl_mutation_uncommitted(fence)
                .await
            {
                crate::warn_event!(
                    "cache.api_key_acl_uncommitted_recovery_failed",
                    api_key_id = key_id,
                    failure_stage = sync_error.stage.as_str(),
                );
            }
            return Err(error.into());
        }
        self.catalog
            .finish_api_key_acl_mutation_committed(fence, updated_at)
            .await
            .map_err(|error| UserAdminError::CommittedButUnpublished {
                user_id,
                cause: format!("Key {key_id} ACL publication failed: {error}"),
            })?;
        self.get_key_detail(user_id, key_id).await
    }

    pub async fn issue_key(
        &self,
        user_id: i64,
        request: CreateUserKeyRequest,
    ) -> Result<UserKeyIssued, UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.issue_key_owned(user_id, request).await })
            .await
            .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn issue_key_owned(
        &self,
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
        let key = UserKeyRepository::issue(
            &self.database,
            CreateUserKeyInput {
                user_id,
                name: request.name,
                description: request.description,
                default_action: request.default_action,
                is_enabled: request.is_enabled,
                expires_at: request.expires_at,
                acl_rules: request.acl_rules,
                created_at: chrono::Utc::now().timestamp_millis().max(0),
            },
            &issuance,
        )
        .await?;
        self.publish_key_change(user_id, key.id, None).await?;
        Ok(UserKeyIssued {
            key: self.key_view(key),
            api_key: secret.to_unprotected_string(),
        })
    }

    pub async fn revoke_key(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .revoke_key_owned(user_id, key_id, expected_revision)
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    pub async fn rotate_key(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<UserKeyIssued, UserAdminError> {
        self.replace_key_secret(
            user_id,
            key_id,
            expected_revision,
            generate_api_key_secret(),
        )
        .await
    }

    pub async fn replace_key_secret(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        api_key: String,
    ) -> Result<UserKeyIssued, UserAdminError> {
        if api_key.is_empty() {
            return Err(UserAdminError::InvalidInput(
                "API Key secret must not be empty".into(),
            ));
        }
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .replace_key_secret_owned(
                    user_id,
                    key_id,
                    expected_revision,
                    SensitiveSecret::new(api_key),
                )
                .await
        })
        .await
        .map_err(|_| UserAdminError::MutationTask)?
    }

    async fn replace_key_secret_owned(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        secret: SensitiveSecret,
    ) -> Result<UserKeyIssued, UserAdminError> {
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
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
        let key = UserKeyRepository::rotate_credential_for_user(
            &self.database,
            user_id,
            key_id,
            expected_revision,
            &issuance,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await?;
        self.publish_key_change(user_id, key_id, Some(&old_hash))
            .await?;
        Ok(UserKeyIssued {
            key: self.key_view(key),
            api_key: secret.to_unprotected_string(),
        })
    }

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

    async fn revoke_key_owned(
        &self,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
    ) -> Result<(), UserAdminError> {
        UserKeyRepository::get_for_user(&self.database, user_id, key_id).await?;
        let old_hash = ApiKeyRepository::get_by_id(&self.database, key_id)
            .await?
            .api_key_hash;
        UserKeyRepository::revoke(
            &self.database,
            key_id,
            expected_revision,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await?;
        self.catalog
            .retire_api_key(key_id, &old_hash)
            .await
            .map_err(|error| UserAdminError::CommittedButUnpublished {
                user_id,
                cause: format!("Key {key_id} revocation cache publication failed: {error}"),
            })?;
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
                "name":"key","default_action":"ALLOW","is_enabled":true,
                "rate_limit_rpm":10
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
        let service = UserAdminService::new(
            runtime,
            catalog,
            governance,
            credit_runtime,
            secrets,
            chrono_tz::UTC,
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
                    default_action: Action::Allow,
                    is_enabled: true,
                    expires_at: None,
                    acl_rules: vec![],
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
                    default_action: Action::Allow,
                    is_enabled: true,
                    expires_at: None,
                    acl_rules: vec![],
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
                    default_action: Action::Deny,
                    is_enabled: true,
                    expires_at: None,
                    acl_rules: vec![],
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.key.name, "first_changed");
        assert_eq!(updated.key.default_action, "DENY");
        assert_eq!(updated.key.revision, first.key.revision + 1);
        assert_eq!(
            catalog_for_test.drain_api_key_acl_fence_order_for_test(),
            [first.key.id]
        );
        let key_hash = ApiKeyRepository::get_by_id(&database, first.key.id)
            .await
            .unwrap()
            .api_key_hash;
        assert_eq!(
            catalog_for_test
                .api_key_acl_trust_state_for_test(&key_hash)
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
                        default_action: Action::Allow,
                        is_enabled: true,
                        expires_at: None,
                        acl_rules: vec![],
                    },
                )
                .await,
            Err(UserAdminError::Repository(
                UserRepositoryError::RevisionConflict
            ))
        ));
        assert_eq!(
            catalog_for_test.drain_api_key_acl_fence_order_for_test(),
            [first.key.id]
        );
        assert_eq!(
            catalog_for_test
                .api_key_acl_trust_state_for_test(&key_hash)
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
        let service = UserAdminService::new(
            runtime,
            catalog,
            governance,
            credit_runtime,
            secrets,
            chrono_tz::UTC,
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
                    default_action: Action::Allow,
                    is_enabled: true,
                    expires_at: None,
                    acl_rules: vec![],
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
