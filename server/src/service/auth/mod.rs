//! Shared User browser authentication and scoped secondary verification.

mod authorization;
mod credentials;
pub(crate) mod password;
pub(crate) mod record;
mod security;
mod self_security;
mod sessions;
mod time;
mod tokens;
mod totp;

use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    net::IpAddr,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

use cyder_database::{
    runtime::DatabaseRuntime,
    user_auth::{UserAuthRepository, UserAuthRepositoryError},
};
use cyder_domain::{
    auth::normalize_password,
    user::{UserRole, Username},
};
use thiserror::Error;
use zeroize::Zeroizing;

use self::password::{PasswordEngine, PasswordOperationError, validate_verifier};
use self::tokens::UserJwtCodec;
use self::totp::{UserTotpChallenge, UserTotpSetupChallenge};
use crate::service::secret_encryption::SecretEncryptionService;
use crate::service::user_model_access::UserModelAccessService;

pub(crate) use authorization::{UserMeView, UserReauthEvidence, UserReauthScope};
pub(crate) use credentials::{
    CreateLoginUser, CredentialMutationError, IssuedUserPassword, ResetUserPassword,
};
pub(crate) use security::{UserSecurityCommand, UserSecurityMutationError, UserSecurityResponse};
pub(crate) use sessions::{
    BootstrapError, PasswordLoginResult, UserAuthTokenPair, UserSessionError,
};
pub(crate) use totp::{UserReauthCredential, UserTotpSetupView};

const SOURCE_CAPACITY: usize = 4_096;
const ACCOUNT_CAPACITY: usize = 4_096;
const GLOBAL_ATTEMPT_LIMIT: usize = 30;
const FAILURE_LIMIT: usize = 5;
const WINDOW_SEC: i64 = 60;
const LOCK_SEC: i64 = 60;
// This valid fixed PHC value keeps unknown and passwordless users on the same
// bounded Argon2 path as a known User. Its verification result is ignored.
const DUMMY_VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
type PublishFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
pub(crate) type PublishUser = Arc<dyn Fn(i64) -> PublishFuture + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PasswordAuthenticatedUser {
    pub user_id: i64,
    pub role: UserRole,
    pub credential_epoch: String,
    pub credential_revision: i64,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub(crate) enum PasswordLoginError {
    #[error("invalid credentials")]
    InvalidCredentials,
    #[error("login rate limited")]
    RateLimited { retry_after: u64 },
    #[error("login system is busy")]
    Busy,
    #[error("login system is unavailable")]
    Unavailable,
}

#[derive(Default)]
struct FailureBucket {
    failures: VecDeque<i64>,
    locked_until: Option<i64>,
}

impl FailureBucket {
    fn prune(&mut self, now: i64) {
        while self
            .failures
            .front()
            .is_some_and(|time| *time <= now - WINDOW_SEC)
        {
            self.failures.pop_front();
        }
        if self.locked_until.is_some_and(|until| until <= now) {
            self.locked_until = None;
        }
    }

    fn retry_after(&self, now: i64) -> Option<u64> {
        self.locked_until
            .filter(|until| *until > now)
            .map(|until| (until - now) as u64)
    }

    fn fail(&mut self, now: i64) {
        if self.locked_until.is_some_and(|until| until > now) {
            return;
        }
        self.failures.push_back(now);
        if self.failures.len() >= FAILURE_LIMIT {
            self.locked_until = Some(now + LOCK_SEC);
            self.failures.clear();
        }
    }

    fn empty(&self) -> bool {
        self.failures.is_empty() && self.locked_until.is_none()
    }
}

#[derive(Default)]
struct LoginProtection {
    sources: HashMap<IpAddr, FailureBucket>,
    accounts: HashMap<String, FailureBucket>,
    global_attempts: VecDeque<i64>,
}

impl LoginProtection {
    fn prune(&mut self, now: i64) {
        self.sources.retain(|_, bucket| {
            bucket.prune(now);
            !bucket.empty()
        });
        self.accounts.retain(|_, bucket| {
            bucket.prune(now);
            !bucket.empty()
        });
        while self
            .global_attempts
            .front()
            .is_some_and(|time| *time <= now - WINDOW_SEC)
        {
            self.global_attempts.pop_front();
        }
    }

    fn precheck(&mut self, source: IpAddr, now: i64) -> Result<(), PasswordLoginError> {
        self.prune(now);
        if let Some(retry_after) = self
            .sources
            .get(&source)
            .and_then(|state| state.retry_after(now))
        {
            return Err(PasswordLoginError::RateLimited { retry_after });
        }
        if !self.sources.contains_key(&source) && self.sources.len() == SOURCE_CAPACITY {
            return Err(PasswordLoginError::Busy);
        }
        if self.global_attempts.len() >= GLOBAL_ATTEMPT_LIMIT {
            let retry_after = self
                .global_attempts
                .front()
                .map_or(1, |time| (time + WINDOW_SEC - now).max(1) as u64);
            return Err(PasswordLoginError::RateLimited { retry_after });
        }
        self.global_attempts.push_back(now);
        Ok(())
    }

    fn check_account(&self, username: &str, now: i64) -> Result<(), PasswordLoginError> {
        if let Some(retry_after) = self
            .accounts
            .get(username)
            .and_then(|state| state.retry_after(now))
        {
            return Err(PasswordLoginError::RateLimited { retry_after });
        }
        if !self.accounts.contains_key(username) && self.accounts.len() == ACCOUNT_CAPACITY {
            return Err(PasswordLoginError::Busy);
        }
        Ok(())
    }

    fn fail(&mut self, source: IpAddr, account: Option<&str>, now: i64) {
        // Recheck capacity because other requests can fill buckets while the
        // password operation runs outside this lock.
        if self.sources.contains_key(&source) || self.sources.len() < SOURCE_CAPACITY {
            self.sources.entry(source).or_default().fail(now);
        }
        if let Some(account) = account {
            if self.accounts.contains_key(account) || self.accounts.len() < ACCOUNT_CAPACITY {
                self.accounts
                    .entry(account.to_owned())
                    .or_default()
                    .fail(now);
            }
        }
    }

    fn succeed(&mut self, source: IpAddr, username: &str) {
        self.sources.remove(&source);
        self.accounts.remove(username);
    }
}

#[derive(Clone)]
pub(crate) struct AuthService {
    database: Arc<DatabaseRuntime>,
    operation_records: Arc<crate::service::operation_audit::OperationAuditService>,
    record: Option<crate::service::operation_audit::CommittedChanges>,
    password_engine: Arc<PasswordEngine>,
    protection: Arc<Mutex<LoginProtection>>,
    now: Clock,
    now_ms: Clock,
    default_currency: cyder_domain::credit::AccountCurrency,
    publish_user: PublishUser,
    user_model_access: Option<Arc<UserModelAccessService>>,
    tokens: Arc<UserJwtCodec>,
    refresh_flights: Arc<Vec<AsyncMutex<()>>>,
    secret_encryption: Arc<SecretEncryptionService>,
    totp_challenges: Arc<Mutex<HashMap<Uuid, UserTotpChallenge>>>,
    totp_protection: Arc<Mutex<LoginProtection>>,
    totp_setup_challenges: Arc<Mutex<HashMap<Uuid, UserTotpSetupChallenge>>>,
    reauth_approvals: Arc<Mutex<HashMap<Uuid, UserReauthEvidence>>>,
}

impl AuthService {
    pub(crate) fn default_currency(&self) -> cyder_domain::credit::AccountCurrency {
        self.default_currency
    }

    pub(crate) fn new_candidate(
        database: Arc<DatabaseRuntime>,
        default_currency: cyder_domain::credit::AccountCurrency,
        publish_user: PublishUser,
        jwt_root_secret: &[u8],
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        let mut service = Self::with_clock(
            database,
            default_currency,
            publish_user,
            jwt_root_secret,
            secret_encryption,
            Arc::new(|| chrono::Utc::now().timestamp()),
        );
        service.now_ms = Arc::new(|| chrono::Utc::now().timestamp_millis());
        service
    }

    pub(crate) fn with_operation_records(
        mut self,
        records: Arc<crate::service::operation_audit::OperationAuditService>,
    ) -> Self {
        self.operation_records = records;
        self
    }
    pub(crate) fn with_committed_changes(
        mut self,
        record: Option<crate::service::operation_audit::CommittedChanges>,
    ) -> Self {
        self.record = record;
        self
    }

    pub(crate) fn with_user_model_access(mut self, access: Arc<UserModelAccessService>) -> Self {
        self.user_model_access = Some(access);
        self
    }

    fn with_clock(
        database: Arc<DatabaseRuntime>,
        default_currency: cyder_domain::credit::AccountCurrency,
        publish_user: PublishUser,
        jwt_root_secret: &[u8],
        secret_encryption: Arc<SecretEncryptionService>,
        now: Clock,
    ) -> Self {
        let seconds = Arc::clone(&now);
        Self {
            operation_records: Arc::new(
                crate::service::operation_audit::OperationAuditService::new(Arc::clone(&database)),
            ),
            record: None,
            database,
            password_engine: Arc::new(PasswordEngine::new()),
            protection: Arc::new(Mutex::new(LoginProtection::default())),
            now,
            now_ms: Arc::new(move || seconds().checked_mul(1_000).unwrap_or(-1)),
            default_currency,
            publish_user,
            user_model_access: None,
            tokens: Arc::new(UserJwtCodec::new(jwt_root_secret)),
            refresh_flights: Arc::new((0..64).map(|_| AsyncMutex::new(())).collect()),
            secret_encryption,
            totp_challenges: Arc::new(Mutex::new(HashMap::new())),
            totp_protection: Arc::new(Mutex::new(LoginProtection::default())),
            totp_setup_challenges: Arc::new(Mutex::new(HashMap::new())),
            reauth_approvals: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn protection(&self) -> std::sync::MutexGuard<'_, LoginProtection> {
        self.protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) async fn verify_password(
        &self,
        source: IpAddr,
        username: &str,
        submitted_password: &str,
    ) -> Result<PasswordAuthenticatedUser, PasswordLoginError> {
        let now = (self.now)();
        if now < 0 {
            return Err(PasswordLoginError::Unavailable);
        }
        self.protection().precheck(source, now)?;
        let account = Username::parse(username)
            .ok()
            .map(|value| value.to_string());
        let credential = match UserAuthRepository::load_by_username(&self.database, username).await
        {
            Ok(credential) => credential,
            Err(
                UserAuthRepositoryError::Inconsistent
                | UserAuthRepositoryError::InvalidCredential(_),
            ) => None,
            Err(_) => return Err(PasswordLoginError::Unavailable),
        };
        if let Some(account) = &account {
            self.protection().check_account(account, now)?;
        }

        // Invalid inputs and missing accounts must not reveal account existence.
        let password = match normalize_password(submitted_password) {
            Ok(password) => password,
            Err(_) => {
                self.protection().fail(source, account.as_deref(), now);
                return Err(PasswordLoginError::InvalidCredentials);
            }
        };
        let verifier = credential
            .as_ref()
            .and_then(|state| state.password_verifier())
            .filter(|value| validate_verifier(value).is_ok())
            .unwrap_or(DUMMY_VERIFIER);
        let result = self
            .password_engine
            .verify(password, Zeroizing::new(verifier.to_owned()))
            .await;
        match result {
            Err(PasswordOperationError::Busy) => return Err(PasswordLoginError::Busy),
            Err(PasswordOperationError::Runtime | PasswordOperationError::InvalidVerifier) => {
                return Err(PasswordLoginError::Unavailable);
            }
            _ => {}
        }
        let valid = result.is_ok()
            && credential.as_ref().is_some_and(|state| {
                state.can_authenticate()
                    && state
                        .password_verifier()
                        .is_some_and(|value| validate_verifier(value).is_ok())
            });
        if !valid {
            self.protection().fail(source, account.as_deref(), now);
            return Err(PasswordLoginError::InvalidCredentials);
        }
        let credential = credential.expect("valid credential was checked");
        // A concurrent reset/disable must not authenticate from a stale snapshot.
        let current = UserAuthRepository::load(&self.database, credential.user_id())
            .await
            .map_err(|_| PasswordLoginError::Unavailable)?;
        if !current.can_authenticate()
            || current.credential_epoch() != credential.credential_epoch()
            || current.credential_revision() != credential.credential_revision()
            || current.role() != credential.role()
            || current.password_verifier() != credential.password_verifier()
        {
            return Err(PasswordLoginError::InvalidCredentials);
        }
        self.protection().succeed(source, username);
        Ok(PasswordAuthenticatedUser {
            user_id: current.user_id(),
            role: current.role(),
            credential_epoch: current.credential_epoch().to_owned(),
            credential_revision: current.credential_revision(),
        })
    }
}

#[cfg(test)]
mod tests;
