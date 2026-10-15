use std::collections::HashMap;
use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::{Arc, Mutex as StdMutex, RwLock};

use cyder_tools::log::{debug, info, warn};
use tokio::sync::Mutex as AsyncMutex;
#[cfg(test)]
use tokio::sync::Notify;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret};
use crate::utils::auth::{
    ManagerAuthContext, REFRESH_TOKEN_ISSUE_SEC, decode_access_token, decode_refresh_token,
    generate_token_jti, get_current_timestamp, issue_access_token, issue_mediator_token,
    issue_refresh_token, manager_jwt_key_id,
};
use cyder_database::error::PersistenceError;
use cyder_database::manager_auth::{ManagerAuthInstance, NewManagerAuthInstance};
use cyder_database::manager_auth::{
    ManagerCredential, ManagerCredentialRepositoryError, ManagerTotpSecret, NewManagerCredential,
    RotatedManagerCredential,
};
use cyder_database::manager_auth::{ManagerTotpRecoveryCode, NewManagerTotpRecoveryCode};
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::auth::{
    BootstrapStatus, ExpectedManagerTotpState, MANAGER_ID, MANAGER_SUBJECT, ManagerReauthEvidence,
    ManagerSecretGovernanceReauth, ManagerTotpPublicState, ManagerTotpSetupAction,
    PasswordPolicyError, normalize_password,
};

mod internals;
pub(crate) mod password;
mod session_operations;
pub(crate) mod totp;
mod usecases;

use password::{
    CredentialUnavailableReason, ManagerCredentialSnapshot, ManagerTotpState, PasswordEngine,
    PasswordOperationError, ReadyManagerCredential,
};
use totp::{
    MANAGER_TOTP_PERIOD_SEC, ManagerTotpPrimitiveError, generate_manager_totp_provisioning,
    generate_manager_totp_recovery_codes, match_manager_totp_step,
    normalize_manager_totp_recovery_code, validate_manager_totp_code,
};

use super::await_cancellation_safe;

const LOGIN_FAILURE_LIMIT: u32 = 5;
const LOGIN_FAILURE_WINDOW_SEC: i64 = 60;
const LOGIN_FAILURE_LOCK_SEC: i64 = 60;
const LOGIN_SOURCE_CAPACITY: usize = 4_096;
const GLOBAL_LOGIN_VERIFICATION_LIMIT: usize = 30;
const GLOBAL_LOGIN_VERIFICATION_WINDOW_SEC: i64 = 60;
pub const REFRESH_FAMILY_IDLE_SEC: i64 = 7 * 24 * 3600;
const ACCESS_CACHE_REFRESH_THRESHOLD_SEC: i64 = 60;
const LOGIN_TOTP_CHALLENGE_TTL_SEC: i64 = 5 * 60;
const SETUP_TOTP_CHALLENGE_TTL_SEC: i64 = 10 * 60;
const LOGIN_TOTP_CHALLENGE_CAPACITY: usize = 256;
const SETUP_TOTP_CHALLENGE_CAPACITY: usize = 64;
const RECOVERY_TOTP_CHALLENGE_CAPACITY: usize = 4;
const TOTP_CHALLENGE_ATTEMPT_LIMIT: u8 = 5;
const TOTP_FAILURE_LIMIT: usize = 5;
const TOTP_FAILURE_WINDOW_SEC: i64 = 60;
const TOTP_FAILURE_LOCK_SEC: i64 = 60;
const TOTP_SOURCE_CAPACITY: usize = 4_096;
const GLOBAL_TOTP_VERIFICATION_LIMIT: usize = 30;
const GLOBAL_TOTP_VERIFICATION_WINDOW_SEC: i64 = 60;
const DUMMY_RECOVERY_CODE: &str = "00000000000000000000";
const DUMMY_RECOVERY_CODE_VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQxMjM0NTY3OA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

type NowFn = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Clone)]
pub struct AuthTokenPair {
    pub refresh_token: String,
    pub access_token: String,
    pub mediator_token: String,
    pub mediator_expires_at: i64,
    pub reauth: Option<ManagerSecretGovernanceReauth>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapStatusError {
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapError {
    AlreadyInitialized,
    PasswordPolicy(PasswordPolicyError),
    Busy,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginError {
    Uninitialized,
    InvalidPassword,
    SourceRateLimited { retry_after: u64 },
    GlobalRateLimited { retry_after: u64 },
    Busy,
    Unavailable,
    Storage,
}

pub enum LoginPasswordResult {
    Authenticated(AuthTokenPair),
    TotpRequired(ManagerLoginTotpChallenge),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginPasswordError {
    Uninitialized,
    InvalidPassword,
    SourceRateLimited { retry_after: u64 },
    GlobalRateLimited { retry_after: u64 },
    Busy,
    ManagerTotpUnavailable,
    Unavailable,
    Storage,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ManagerLoginTotpChallenge {
    pub challenge: Uuid,
    pub expires_in: u64,
}

impl std::fmt::Debug for ManagerLoginTotpChallenge {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ManagerLoginTotpChallenge(<redacted>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerTotpVerificationError {
    Required,
    Invalid,
    StepReplayed { retry_after: u64 },
    StepStale { retry_after: u64 },
    SourceRateLimited { retry_after: u64 },
    GlobalRateLimited { retry_after: u64 },
    ChallengeInvalidOrExpired,
    ChallengeAttemptsExhausted,
    Unavailable,
    StateConflict,
    CurrentPasswordInvalid,
    RecoveryCredentialsInvalid,
    Busy,
    Storage,
    RequestInvalid,
    ReauthRequired,
    ReauthMethodChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerTotpSensitiveVerification {
    Disabled,
    Verified,
}

pub enum ManagerReauthCredential<'a> {
    Password(&'a str),
    Totp(&'a str),
}

pub struct ManagerTotpSetup {
    pub challenge: Uuid,
    pub manual_secret: SensitiveSecret,
    pub otpauth_uri: SensitiveSecret,
    pub expires_in: u64,
}

impl std::fmt::Debug for ManagerTotpSetup {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ManagerTotpSetup(<redacted>)")
    }
}

pub struct ManagerTotpRecoveryCodes(Vec<SensitiveSecret>);

impl ManagerTotpRecoveryCodes {
    pub fn expose(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(SensitiveSecret::expose)
    }
}

impl std::fmt::Debug for ManagerTotpRecoveryCodes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ManagerTotpRecoveryCodes(<redacted>)")
    }
}

pub struct ManagerTotpLifecycleResult {
    pub tokens: AuthTokenPair,
    pub state: ManagerTotpPublicState,
    pub recovery_codes: Option<ManagerTotpRecoveryCodes>,
    pub revoked_sessions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotatePasswordError {
    InvalidCurrentPassword,
    PasswordPolicy(PasswordPolicyError),
    SamePassword,
    Totp(ManagerTotpVerificationError),
    Busy,
    EpochConflict,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshError {
    Invalid,
    EpochMismatch,
    Replay,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessTokenError {
    Invalid,
    Replay,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogoutError {
    InvalidCredential,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessCredentialError {
    EpochMismatchOrUninitialized,
    Unavailable,
    SessionInvalid,
    SessionUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionValidationError {
    Invalid,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedAccessToken {
    token: String,
    access_jti: String,
    expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveManagerSession {
    manager_id: i64,
    manager_subject: String,
    session_version: i64,
    expires_at: i64,
    credential_epoch: Uuid,
    current_refresh_jti: String,
    refresh_generation: i64,
    current_refresh_token: String,
    access: Option<CachedAccessToken>,
    secret_governance_reauth: Option<ManagerSecretGovernanceReauth>,
}

impl ActiveManagerSession {
    fn from_persisted(instance: &ManagerAuthInstance) -> Option<Self> {
        let credential_epoch = Uuid::parse_str(&instance.credential_epoch).ok()?;
        let current_refresh_token = issue_refresh_token(
            MANAGER_ID,
            instance.id,
            &instance.current_refresh_jti,
            instance.refresh_generation,
            &credential_epoch,
            instance.last_rotated_at,
            instance.absolute_expires_at,
        );
        Some(Self {
            manager_id: instance.manager_id,
            manager_subject: instance.manager_subject.clone(),
            session_version: instance.session_version,
            expires_at: instance.idle_expires_at.min(instance.absolute_expires_at),
            credential_epoch,
            current_refresh_jti: instance.current_refresh_jti.clone(),
            refresh_generation: instance.refresh_generation,
            current_refresh_token,
            access: None,
            secret_governance_reauth: None,
        })
    }

    fn from_token_pair(instance: &ManagerAuthInstance, pair: &AuthTokenPair) -> Option<Self> {
        let mut session = Self::from_persisted(instance)?;
        let access = decode_access_token(&pair.access_token).ok()?;
        session.current_refresh_token = pair.refresh_token.clone();
        session.access = Some(CachedAccessToken {
            token: pair.access_token.clone(),
            access_jti: access.access_jti,
            expires_at: access.expires_at,
        });
        session.secret_governance_reauth = pair.reauth;
        Some(session)
    }
}

#[derive(Debug)]
enum SessionRegistryState {
    Ready(HashMap<i64, ActiveManagerSession>),
    Unavailable,
}

#[derive(Debug, Default)]
struct SourceLoginFailureState {
    failures: VecDeque<i64>,
    locked_until: Option<i64>,
}

#[derive(Debug, Default)]
struct LoginProtectionState {
    sources: HashMap<IpAddr, SourceLoginFailureState>,
    global_verifications: VecDeque<i64>,
}

#[derive(Debug, Default)]
struct TotpProtectionState {
    sources: HashMap<IpAddr, SourceLoginFailureState>,
    global_verifications: VecDeque<i64>,
}

struct LoginTotpChallenge {
    credential_epoch: Uuid,
    source: IpAddr,
    expires_at: i64,
    attempts: u8,
}

struct SetupTotpChallenge {
    action: ManagerTotpSetupAction,
    login_instance_id: i64,
    credential_epoch: Uuid,
    source: IpAddr,
    expires_at: i64,
    attempts: u8,
    manual_secret: SensitiveSecret,
}

struct RecoveryTotpChallenge {
    credential_epoch: Uuid,
    source: IpAddr,
    expires_at: i64,
    attempts: u8,
    manual_secret: SensitiveSecret,
}

#[derive(Default)]
struct TotpChallengeState {
    login: HashMap<Uuid, LoginTotpChallenge>,
    setup: HashMap<Uuid, SetupTotpChallenge>,
    recovery: HashMap<Uuid, RecoveryTotpChallenge>,
}

#[derive(Clone)]
pub struct ManagerAuthService {
    database: Arc<DatabaseRuntime>,
    login_protection: Arc<StdMutex<LoginProtectionState>>,
    totp_protection: Arc<StdMutex<TotpProtectionState>>,
    totp_challenges: Arc<StdMutex<TotpChallengeState>>,
    credential_snapshot: Arc<RwLock<ManagerCredentialSnapshot>>,
    session_registry: Arc<RwLock<SessionRegistryState>>,
    access_flights: Arc<StdMutex<HashMap<i64, Arc<AsyncMutex<()>>>>>,
    credential_lifecycle: Arc<AsyncMutex<()>>,
    password_engine: Arc<PasswordEngine>,
    secret_encryption: Arc<SecretEncryptionService>,
    now: NowFn,
    #[cfg(test)]
    before_publication_gate: Arc<StdMutex<Option<ManagerAuthPublicationTestGate>>>,
}

#[cfg(test)]
#[derive(Clone)]
struct ManagerAuthPublicationTestGate {
    reached: Arc<Notify>,
    resume: Arc<Notify>,
    completed: Arc<Notify>,
}

#[cfg(test)]
impl ManagerAuthPublicationTestGate {
    async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    fn resume(&self) {
        self.resume.notify_one();
    }

    async fn wait_until_completed(&self) {
        self.completed.notified().await;
    }
}

impl ManagerAuthService {
    pub(crate) async fn new(
        database: Arc<DatabaseRuntime>,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        Self::new_with_clock(database, Arc::new(get_current_timestamp), secret_encryption).await
    }

    #[cfg(test)]
    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }

    #[cfg(test)]
    pub(crate) fn database_runtime_for_test(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.database)
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test(database: Arc<DatabaseRuntime>, now: NowFn) -> Self {
        Self::new_with_clock(
            database,
            now,
            Arc::new(SecretEncryptionService::from_config(
                &crate::config::SecretEncryptionConfig::default(),
            )),
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn new_for_test_with_secret_encryption(
        database: Arc<DatabaseRuntime>,
        now: NowFn,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        Self::new_with_clock(database, now, secret_encryption).await
    }

    async fn new_with_clock(
        database: Arc<DatabaseRuntime>,
        now: NowFn,
        secret_encryption: Arc<SecretEncryptionService>,
    ) -> Self {
        let current_time = now();
        let credential_snapshot =
            ManagerCredentialSnapshot::load(&database, &secret_encryption).await;
        if let ManagerCredentialSnapshot::Unavailable(reason) = &credential_snapshot {
            warn!(
                "{}",
                crate::logging::event_message_with_fields(
                    "manager.auth.credential_snapshot_unavailable",
                    &[("reason", Some(snapshot_reason_code(*reason).to_string()))],
                )
            );
        }
        if let ManagerCredentialSnapshot::Ready(ready) = &credential_snapshot
            && let ManagerTotpState::Unavailable {
                reason, enabled_at, ..
            } = ready.totp()
        {
            warn!(
                "{}",
                crate::logging::event_message_with_fields(
                    "manager.auth.totp_snapshot_unavailable",
                    &[
                        (
                            "reason",
                            Some(manager_totp_unavailable_reason_code(*reason).to_string()),
                        ),
                        ("enabled_at", enabled_at.map(|value| value.to_string())),
                    ],
                )
            );
        }

        if ManagerAuthInstance::revoke_signing_key_mismatches(
            &database,
            manager_jwt_key_id(),
            current_time,
        )
        .await
        .is_err()
        {
            warn!(
                "{}",
                crate::logging::event_message_with_fields(
                    "manager.auth.signing_key_session_revocation_failed",
                    &[("reason", Some("storage".to_string()))],
                )
            );
        }
        if ManagerAuthInstance::cleanup_expired_instances(&database, current_time)
            .await
            .is_err()
        {
            warn!(
                "{}",
                crate::logging::event_message_with_fields(
                    "manager.auth.session_cleanup_failed",
                    &[("reason", Some("storage".to_string()))],
                )
            );
        }
        let session_registry =
            match ManagerAuthInstance::list_active_instances(&database, current_time).await {
                Ok(instances) => Self::registry_from_instances(instances),
                Err(_) => {
                    warn!(
                        "{}",
                        crate::logging::event_message_with_fields(
                            "manager.auth.session_registry_unavailable",
                            &[("reason", Some("storage".to_string()))],
                        )
                    );
                    SessionRegistryState::Unavailable
                }
            };

        Self {
            database,
            login_protection: Arc::new(StdMutex::new(LoginProtectionState::default())),
            totp_protection: Arc::new(StdMutex::new(TotpProtectionState::default())),
            totp_challenges: Arc::new(StdMutex::new(TotpChallengeState::default())),
            credential_snapshot: Arc::new(RwLock::new(credential_snapshot)),
            session_registry: Arc::new(RwLock::new(session_registry)),
            access_flights: Arc::new(StdMutex::new(HashMap::new())),
            credential_lifecycle: Arc::new(AsyncMutex::new(())),
            password_engine: Arc::new(PasswordEngine::new()),
            secret_encryption,
            now,
            #[cfg(test)]
            before_publication_gate: Arc::new(StdMutex::new(None)),
        }
    }
}

fn unique_challenge_id<T>(challenges: &HashMap<Uuid, T>) -> Uuid {
    loop {
        let challenge = Uuid::new_v4();
        if !challenges.contains_key(&challenge) {
            return challenge;
        }
    }
}

fn public_totp_state(state: &ManagerTotpState) -> ManagerTotpPublicState {
    match state {
        ManagerTotpState::Disabled => ManagerTotpPublicState::Disabled,
        ManagerTotpState::Enabled(totp) => ManagerTotpPublicState::Enabled {
            enabled_at: totp.enabled_at(),
        },
        ManagerTotpState::Unavailable { enabled_at, .. } => ManagerTotpPublicState::Unavailable {
            enabled_at: *enabled_at,
        },
    }
}

fn counts_challenge_attempt(error: ManagerTotpVerificationError) -> bool {
    matches!(
        error,
        ManagerTotpVerificationError::Invalid
            | ManagerTotpVerificationError::StepReplayed { .. }
            | ManagerTotpVerificationError::StepStale { .. }
            | ManagerTotpVerificationError::RecoveryCredentialsInvalid
    )
}

fn totp_retry_after(now: i64) -> u64 {
    (MANAGER_TOTP_PERIOD_SEC - now.rem_euclid(MANAGER_TOTP_PERIOD_SEC)).max(1) as u64
}

fn map_access_to_totp_error(error: AccessCredentialError) -> ManagerTotpVerificationError {
    match error {
        AccessCredentialError::EpochMismatchOrUninitialized
        | AccessCredentialError::SessionInvalid => ManagerTotpVerificationError::StateConflict,
        AccessCredentialError::Unavailable | AccessCredentialError::SessionUnavailable => {
            ManagerTotpVerificationError::Unavailable
        }
    }
}

fn map_login_error_to_password_error(error: LoginError) -> LoginPasswordError {
    match error {
        LoginError::Uninitialized => LoginPasswordError::Uninitialized,
        LoginError::InvalidPassword => LoginPasswordError::InvalidPassword,
        LoginError::SourceRateLimited { retry_after } => {
            LoginPasswordError::SourceRateLimited { retry_after }
        }
        LoginError::GlobalRateLimited { retry_after } => {
            LoginPasswordError::GlobalRateLimited { retry_after }
        }
        LoginError::Busy => LoginPasswordError::Busy,
        LoginError::Unavailable => LoginPasswordError::Unavailable,
        LoginError::Storage => LoginPasswordError::Storage,
    }
}

fn map_login_password_error(error: LoginPasswordError) -> LoginError {
    match error {
        LoginPasswordError::Uninitialized => LoginError::Uninitialized,
        LoginPasswordError::InvalidPassword => LoginError::InvalidPassword,
        LoginPasswordError::SourceRateLimited { retry_after } => {
            LoginError::SourceRateLimited { retry_after }
        }
        LoginPasswordError::GlobalRateLimited { retry_after } => {
            LoginError::GlobalRateLimited { retry_after }
        }
        LoginPasswordError::Busy => LoginError::Busy,
        LoginPasswordError::ManagerTotpUnavailable | LoginPasswordError::Unavailable => {
            LoginError::Unavailable
        }
        LoginPasswordError::Storage => LoginError::Storage,
    }
}

fn map_login_error_to_totp_error(error: LoginError) -> ManagerTotpVerificationError {
    match error {
        LoginError::SourceRateLimited { retry_after } => {
            ManagerTotpVerificationError::SourceRateLimited { retry_after }
        }
        LoginError::GlobalRateLimited { retry_after } => {
            ManagerTotpVerificationError::GlobalRateLimited { retry_after }
        }
        LoginError::Busy => ManagerTotpVerificationError::Busy,
        LoginError::Storage => ManagerTotpVerificationError::Storage,
        LoginError::Uninitialized | LoginError::InvalidPassword | LoginError::Unavailable => {
            ManagerTotpVerificationError::Unavailable
        }
    }
}

fn map_totp_repository_error(
    error: ManagerCredentialRepositoryError,
) -> ManagerTotpVerificationError {
    match error {
        ManagerCredentialRepositoryError::EpochConflict
        | ManagerCredentialRepositoryError::StateConflict
        | ManagerCredentialRepositoryError::TotpStepConflict
        | ManagerCredentialRepositoryError::AlreadyInitialized => {
            ManagerTotpVerificationError::StateConflict
        }
        ManagerCredentialRepositoryError::RecoveryCodeConflict => {
            ManagerTotpVerificationError::RecoveryCredentialsInvalid
        }
        ManagerCredentialRepositoryError::ContractViolation(_)
        | ManagerCredentialRepositoryError::Storage(_) => ManagerTotpVerificationError::Storage,
    }
}

fn new_session(
    refresh_jti: &str,
    credential_epoch: &Uuid,
    now: i64,
    idle_expires_at: i64,
    absolute_expires_at: i64,
) -> NewManagerAuthInstance {
    NewManagerAuthInstance {
        id: crate::service::id_generator::generate_id(),
        manager_id: MANAGER_ID,
        manager_subject: MANAGER_SUBJECT.to_string(),
        current_refresh_jti: refresh_jti.to_string(),
        refresh_generation: cyder_database::manager_auth::INITIAL_REFRESH_GENERATION,
        session_version: cyder_database::manager_auth::INITIAL_SESSION_VERSION,
        signing_key_id: manager_jwt_key_id().to_string(),
        credential_epoch: credential_epoch.to_string(),
        created_at: now,
        last_rotated_at: now,
        idle_expires_at,
        absolute_expires_at,
        revoked_at: None,
        revoked_reason: None,
    }
}

fn issue_token_pair(
    session: &ManagerAuthInstance,
    refresh_jti: &str,
    credential_epoch: Uuid,
    now: i64,
    refresh_expires_at: i64,
) -> AuthTokenPair {
    let access_jti = generate_token_jti();
    AuthTokenPair {
        refresh_token: issue_refresh_token(
            MANAGER_ID,
            session.id,
            refresh_jti,
            session.refresh_generation,
            &credential_epoch,
            now,
            refresh_expires_at,
        ),
        access_token: issue_access_token(
            MANAGER_ID,
            session.id,
            &access_jti,
            session.session_version,
            &credential_epoch,
            now,
        ),
        mediator_token: issue_mediator_token(
            session.id,
            &credential_epoch,
            now,
            session.absolute_expires_at,
        ),
        mediator_expires_at: session.absolute_expires_at,
        reauth: None,
    }
}

fn map_bootstrap_password_error(error: PasswordOperationError) -> BootstrapError {
    match error {
        PasswordOperationError::Busy => BootstrapError::Busy,
        PasswordOperationError::IncorrectPassword => BootstrapError::Storage,
        PasswordOperationError::InvalidVerifier | PasswordOperationError::Runtime => {
            BootstrapError::Storage
        }
    }
}

fn map_rotate_password_error(error: PasswordOperationError) -> RotatePasswordError {
    match error {
        PasswordOperationError::Busy => RotatePasswordError::Busy,
        PasswordOperationError::IncorrectPassword => RotatePasswordError::InvalidCurrentPassword,
        PasswordOperationError::InvalidVerifier | PasswordOperationError::Runtime => {
            RotatePasswordError::Storage
        }
    }
}

fn map_bootstrap_repository_error(error: ManagerCredentialRepositoryError) -> BootstrapError {
    match error {
        ManagerCredentialRepositoryError::AlreadyInitialized => BootstrapError::AlreadyInitialized,
        ManagerCredentialRepositoryError::EpochConflict
        | ManagerCredentialRepositoryError::StateConflict
        | ManagerCredentialRepositoryError::TotpStepConflict
        | ManagerCredentialRepositoryError::RecoveryCodeConflict
        | ManagerCredentialRepositoryError::ContractViolation(_)
        | ManagerCredentialRepositoryError::Storage(_) => BootstrapError::Storage,
    }
}

fn map_rotate_repository_error(error: ManagerCredentialRepositoryError) -> RotatePasswordError {
    match error {
        ManagerCredentialRepositoryError::EpochConflict => RotatePasswordError::EpochConflict,
        ManagerCredentialRepositoryError::AlreadyInitialized
        | ManagerCredentialRepositoryError::StateConflict
        | ManagerCredentialRepositoryError::TotpStepConflict
        | ManagerCredentialRepositoryError::RecoveryCodeConflict
        | ManagerCredentialRepositoryError::ContractViolation(_)
        | ManagerCredentialRepositoryError::Storage(_) => RotatePasswordError::Storage,
    }
}

fn snapshot_reason_code(reason: CredentialUnavailableReason) -> &'static str {
    match reason {
        CredentialUnavailableReason::Storage => "storage",
        CredentialUnavailableReason::InvalidIdentity => "invalid_identity",
        CredentialUnavailableReason::InvalidVerifier => "invalid_verifier",
        CredentialUnavailableReason::InvalidEpoch => "invalid_epoch",
    }
}

fn manager_totp_unavailable_reason_code(
    reason: password::ManagerTotpUnavailableReason,
) -> &'static str {
    match reason {
        password::ManagerTotpUnavailableReason::IncompleteStoredSecret => "incomplete_fields",
        password::ManagerTotpUnavailableReason::InvalidStoredSecret => "invalid_format",
        password::ManagerTotpUnavailableReason::DecryptFailed => "decrypt_failed",
        password::ManagerTotpUnavailableReason::InvalidSecret => "invalid_secret",
    }
}

#[cfg(test)]
mod tests;
