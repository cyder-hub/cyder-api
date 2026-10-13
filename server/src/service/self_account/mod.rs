//! Browser self-account scope. Every subject comes from a live access session
//! and the current User row, never a request body or resource path.

use std::sync::Arc;

use cyder_database::{
    runtime::DatabaseRuntime,
    user::{UserKeyRepository, UserKeySnapshot, UserRepositoryError},
};
use thiserror::Error;

use crate::service::auth::{AuthService, UserMeView, UserSessionError};
use crate::service::{
    catalog::CatalogService, secret_encryption::SecretEncryptionService,
    sensitive_content::SensitiveContentService, user_keys::UserKeyCommandService,
    user_model_access::UserModelAccessService,
};

mod catalog;
mod connection;
mod credit;
mod home;
mod keys;
mod pricing;
mod records;
mod safe_error;
pub(crate) use safe_error::SelfQueryError;
mod sensitive_content;
pub(crate) mod statistics;
pub(crate) use catalog::{ModelBillingClass, SelfModelPage, SelfModelQuery};
pub(crate) use home::{SelfHomeStatistics, SelfOverview};
pub(crate) use keys::{CreateSelfKey, SelfKeyError, SelfKeyIssued, SelfKeyPage};
pub(crate) use pricing::SelfModelPrices;
pub(crate) use records::{SelfRecordDetail, SelfRecordFilters, SelfRecordOptions, SelfRecordPage};
pub(crate) use sensitive_content::SelfSensitiveContentError;

#[derive(Clone, Debug)]
pub(crate) struct SelfSubject {
    view: UserMeView,
    credential_epoch: String,
    session_id: i64,
}

impl SelfSubject {
    pub(crate) fn session_id(&self) -> i64 {
        self.session_id
    }

    pub(crate) fn user_id(&self) -> i64 {
        self.view.user_id
    }

    pub(crate) fn view(&self) -> UserMeView {
        self.view.clone()
    }

    pub(crate) fn credential_epoch(&self) -> &str {
        &self.credential_epoch
    }
}

#[derive(Debug, Error)]
pub(crate) enum SelfAccountError {
    #[error(transparent)]
    Session(#[from] UserSessionError),
    #[error("resource was not found")]
    NotFound,
    #[error("invalid self-account request")]
    Invalid,
    #[error("self-account data is unavailable")]
    Unavailable,
    #[error("personal query capacity exceeded")]
    QueryBusy,
    #[error("personal query timed out")]
    QueryTimeout,
}

#[derive(Clone)]
pub(crate) struct SelfAccountService {
    database: Arc<DatabaseRuntime>,
    auth: Arc<AuthService>,
    secret_encryption: Arc<SecretEncryptionService>,
    key_commands: UserKeyCommandService,
    catalog: Arc<CatalogService>,
    model_access: Arc<UserModelAccessService>,
    sensitive_content: Arc<SensitiveContentService>,
}

impl SelfAccountService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        auth: Arc<AuthService>,
        secret_encryption: Arc<SecretEncryptionService>,
        key_commands: UserKeyCommandService,
        catalog: Arc<CatalogService>,
        model_access: Arc<UserModelAccessService>,
        sensitive_content: Arc<SensitiveContentService>,
    ) -> Self {
        Self {
            database,
            auth,
            secret_encryption,
            key_commands,
            catalog,
            model_access,
            sensitive_content,
        }
    }

    pub(crate) async fn subject(
        &self,
        access_token: &str,
    ) -> Result<SelfSubject, SelfAccountError> {
        let context = self.auth.validate_access(access_token).await?;
        Ok(SelfSubject {
            view: UserMeView::from(&context),
            credential_epoch: context.credential_epoch,
            session_id: context.session_id,
        })
    }

    /// Same result for a nonexistent Key and another User's Key. Later self
    /// commands use this before any credential or record lookup.
    pub(crate) async fn owned_key(
        &self,
        subject: &SelfSubject,
        key_id: i64,
    ) -> Result<UserKeySnapshot, SelfAccountError> {
        if key_id <= 0 {
            return Err(SelfAccountError::NotFound);
        }
        match UserKeyRepository::get_for_user(&self.database, subject.user_id(), key_id).await {
            Ok(key) => Ok(key),
            Err(UserRepositoryError::NotFound(_) | UserRepositoryError::InvalidKey(_)) => {
                Err(SelfAccountError::NotFound)
            }
            Err(_) => Err(SelfAccountError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::app_state::create_test_app_state;
    use cyder_database::{
        TestDatabase,
        api_key::ApiKeyIssuance,
        startup::StartupDatabaseConnection,
        user::CreateUserKeyInput,
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    use std::time::Duration;

    #[tokio::test]
    async fn key_scope_hides_other_users_keys_as_missing() {
        let database = TestDatabase::new_sqlite_default("self-account-scope.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                database.database_url(),
                Duration::from_secs(5),
                database.runtime().id_generator().as_ref(),
                AccountCurrency::Usd,
            )
            .unwrap(),
        );
        let state = create_test_app_state(database.clone()).await;
        let admin = state
            .auth()
            .bootstrap_admin("a sufficiently long admin password 123")
            .await
            .unwrap();
        let service = state.self_account();
        let subject = service.subject(&admin.access_token).await.unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let other = UserAuthRepository::create_user(
            database.runtime().as_ref(),
            CreateAuthenticatedUserInput {
                username: "other_self_owner".into(),
                nickname: "Other Owner".into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
                credential_epoch: "018fa7d8-6a00-7c9a-8f7e-111111111111".into(),
                now_ms: now,
                now_sec: now / 1_000,
            },
        ).await.unwrap();
        let own_id = database.runtime().id_generator().generate_id();
        let own_key = UserKeyRepository::issue(
            database.runtime().as_ref(),
            CreateUserKeyInput {
                user_id: subject.user_id(),
                name: "admin-owned".into(),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: now,
            },
            &ApiKeyIssuance::new(own_id, "cyder-admin-owned", None),
        )
        .await
        .unwrap();
        let other_id = database.runtime().id_generator().generate_id();
        let other_key = UserKeyRepository::issue(
            database.runtime().as_ref(),
            CreateUserKeyInput {
                user_id: other.user_id,
                name: "other-owned".into(),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: now,
            },
            &ApiKeyIssuance::new(other_id, "cyder-other-owned", None),
        )
        .await
        .unwrap();
        assert_eq!(
            service.owned_key(&subject, own_key.id).await.unwrap().id,
            own_key.id
        );
        assert!(matches!(
            service.owned_key(&subject, other_key.id).await,
            Err(SelfAccountError::NotFound)
        ));
        assert!(matches!(
            service.owned_key(&subject, i64::MAX).await,
            Err(SelfAccountError::NotFound)
        ));
        assert!(matches!(
            service.owned_key(&subject, 0).await,
            Err(SelfAccountError::NotFound)
        ));
        database.runtime().close_and_drain().await;
    }
}
