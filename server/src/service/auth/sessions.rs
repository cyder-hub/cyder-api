use std::net::IpAddr;

use cyder_database::user_auth::{
    AuthRequestContext, BootstrapAdminInput, NewUserSession, RefreshRotation, UserAuthRepository,
    UserAuthRepositoryError, UserAuthSession, UserSessionRepository, UserSessionRepositoryError,
};
use cyder_domain::{
    auth::{normalize_password, normalize_password_change},
    user::UserRole,
};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::self_security::SelfSecurityIdentity;
use cyder_domain::operation_audit::OperationKind;

use super::{
    AuthService, PasswordAuthenticatedUser, PasswordLoginError, UserMeView, UserReauthEvidence,
    UserReauthScope,
    password::PasswordOperationError,
    tokens::{REFRESH_ABSOLUTE_SEC, REFRESH_IDLE_SEC},
    totp::UserTotpChallengeView,
};

pub(crate) struct UserAuthTokenPair {
    pub access_token: String,
    pub mediator_token: String,
    /// Remains server-side; the browser receives only the mediator cookie.
    pub refresh_token: String,
}

impl std::fmt::Debug for UserAuthTokenPair {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("UserAuthTokenPair(<redacted>)")
    }
}

pub(crate) enum PasswordLoginResult {
    Authenticated(UserAuthTokenPair),
    SecondFactorRequired(UserTotpChallengeView),
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BootstrapError {
    #[error("administrator is already initialized")]
    AlreadyInitialized,
    #[error("reserved administrator username is occupied")]
    NameConflict,
    #[error("administrator password is invalid")]
    PasswordPolicy,
    #[error("password hashing is busy")]
    Busy,
    #[error("administrator bootstrap is unavailable")]
    Unavailable,
    #[error("administrator bootstrap committed but response outcome is unknown")]
    OutcomeUnknown,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UserSessionError {
    #[error("invalid or expired login credential")]
    Invalid,
    #[error("refresh token replay revoked the session")]
    Replay,
    #[error("secondary verification for the current account is required")]
    SecondFactorRequired,
    #[error("the current account lacks permission for this action")]
    Forbidden,
    #[error("new password is invalid or unchanged")]
    PasswordPolicy,
    #[error("login operation is busy")]
    Busy,
    #[error("login session storage is unavailable")]
    Unavailable,
    #[error("login mutation outcome is unknown; reauthenticate before retrying")]
    OutcomeUnknown,
}

impl From<PasswordLoginError> for UserSessionError {
    fn from(error: PasswordLoginError) -> Self {
        match error {
            PasswordLoginError::Busy | PasswordLoginError::RateLimited { .. } => Self::Busy,
            PasswordLoginError::InvalidCredentials => Self::Invalid,
            PasswordLoginError::Unavailable => Self::Unavailable,
        }
    }
}

fn map_session_error(error: UserSessionRepositoryError) -> UserSessionError {
    match error {
        UserSessionRepositoryError::InvalidInput | UserSessionRepositoryError::Inconsistent => {
            UserSessionError::Invalid
        }
        _ => UserSessionError::Unavailable,
    }
}

fn map_credential_error(error: UserAuthRepositoryError) -> UserSessionError {
    match error {
        UserAuthRepositoryError::CredentialRevisionConflict
        | UserAuthRepositoryError::SessionConflict
        | UserAuthRepositoryError::NotFound(_)
        | UserAuthRepositoryError::InvalidCredential(_) => UserSessionError::Invalid,
        _ => UserSessionError::Unavailable,
    }
}

impl AuthService {
    pub(crate) async fn bootstrap_status(&self) -> Result<bool, BootstrapError> {
        UserAuthRepository::load_by_username(&self.database, "admin")
            .await
            .map(|row| row.is_some_and(|row| row.role().is_admin()))
            .map_err(|_| BootstrapError::Unavailable)
    }

    pub(crate) async fn bootstrap_admin(
        &self,
        password: &str,
    ) -> Result<UserAuthTokenPair, BootstrapError> {
        if self.bootstrap_status().await? {
            return Err(BootstrapError::AlreadyInitialized);
        }
        let password = normalize_password(password).map_err(|_| BootstrapError::PasswordPolicy)?;
        let verifier = self
            .password_engine
            .hash(password)
            .await
            .map_err(|error| match error {
                PasswordOperationError::Busy => BootstrapError::Busy,
                _ => BootstrapError::Unavailable,
            })?;
        let now = (self.now)();
        let (idle, absolute) = self
            .session_times(now)
            .map_err(|_| BootstrapError::Unavailable)?;
        let created = UserAuthRepository::bootstrap_admin(
            &self.database,
            BootstrapAdminInput {
                nickname: "Administrator".into(),
                currency: self.default_currency,
                password_verifier: verifier.to_string(),
                credential_epoch: Uuid::new_v4().to_string(),
                now_ms: now.checked_mul(1_000).ok_or(BootstrapError::Unavailable)?,
                now_sec: now,
                session: self.new_session(idle, absolute),
            },
        )
        .await
        .map_err(|error| match error {
            UserAuthRepositoryError::AlreadyInitialized => BootstrapError::AlreadyInitialized,
            UserAuthRepositoryError::AdminNameConflict => BootstrapError::NameConflict,
            _ => BootstrapError::Unavailable,
        })?;
        (self.publish_user)(created.user_id)
            .await
            .map_err(|_| BootstrapError::OutcomeUnknown)?;
        let session =
            UserSessionRepository::get_owned(&self.database, created.user_id, created.session_id)
                .await
                .map_err(|_| BootstrapError::OutcomeUnknown)?
                .ok_or(BootstrapError::OutcomeUnknown)?;
        self.issue_pair(&session, now)
            .map_err(|_| BootstrapError::OutcomeUnknown)
    }

    pub(super) fn session_times(&self, now: i64) -> Result<(i64, i64), UserSessionError> {
        let absolute = now
            .checked_add(REFRESH_ABSOLUTE_SEC)
            .ok_or(UserSessionError::Unavailable)?;
        let idle = now
            .checked_add(REFRESH_IDLE_SEC)
            .ok_or(UserSessionError::Unavailable)?
            .min(absolute);
        Ok((idle, absolute))
    }

    pub(super) fn new_session(&self, idle: i64, absolute: i64) -> NewUserSession {
        NewUserSession {
            refresh_jti: Uuid::new_v4().to_string(),
            signing_key_id: self.tokens.key_id().to_owned(),
            idle_expires_at: idle,
            absolute_expires_at: absolute,
        }
    }

    pub(super) fn issue_pair(
        &self,
        session: &UserAuthSession,
        now: i64,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let access_token = self
            .tokens
            .issue_access(
                session.user_id,
                session.id,
                session.session_version,
                &session.credential_epoch,
                now,
            )
            .map_err(|_| UserSessionError::Unavailable)?;
        let refresh_token = self
            .tokens
            .issue_refresh(
                session.user_id,
                session.id,
                &session.current_refresh_jti,
                session.refresh_generation,
                &session.credential_epoch,
                session.last_rotated_at,
                session.absolute_expires_at,
            )
            .map_err(|_| UserSessionError::Unavailable)?;
        let mediator_token = self
            .tokens
            .issue_mediator(
                session.user_id,
                session.id,
                &session.credential_epoch,
                now,
                session.absolute_expires_at,
            )
            .map_err(|_| UserSessionError::Unavailable)?;
        Ok(UserAuthTokenPair {
            access_token,
            refresh_token,
            mediator_token,
        })
    }

    pub(crate) async fn login_user_password(
        &self,
        source: IpAddr,
        username: &str,
        password: &str,
    ) -> Result<PasswordLoginResult, UserSessionError> {
        let verified = self.verify_password(source, username, password).await?;
        if self.user_totp_enabled(verified.user_id).await? {
            return self
                .begin_user_totp_challenge(source, verified)
                .map(PasswordLoginResult::SecondFactorRequired);
        }
        self.login_verified_after_second_factor(&verified)
            .await
            .map(PasswordLoginResult::Authenticated)
    }

    /// Password verification plus the User's TOTP, when bound, precede this call.
    pub(super) async fn login_verified_after_second_factor(
        &self,
        verified: &PasswordAuthenticatedUser,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let now = (self.now)();
        let (idle, absolute) = self.session_times(now)?;
        let created = UserSessionRepository::create(
            &self.database,
            verified.user_id,
            verified.credential_epoch.clone(),
            now,
            self.new_session(idle, absolute),
        )
        .await
        .map_err(map_session_error)?
        .ok_or(UserSessionError::Invalid)?;
        // The database row is the authority for owner and epoch, including a
        // reset or disable racing between password verification and creation.
        self.issue_pair(&created, now)
    }

    pub(crate) async fn validate_access(
        &self,
        token: &str,
    ) -> Result<AuthRequestContext, UserSessionError> {
        let now = (self.now)();
        let claims = self
            .tokens
            .decode_access(token, now)
            .map_err(|_| UserSessionError::Invalid)?;
        let context = UserSessionRepository::validate_context(
            &self.database,
            claims.user_id,
            claims.session_id,
            &claims.credential_epoch,
            self.tokens.key_id(),
            now,
        )
        .await
        .map_err(map_session_error)?
        .ok_or(UserSessionError::Invalid)?;
        if context.session_version != claims.session_version {
            return Err(UserSessionError::Invalid);
        }
        Ok(context)
    }

    pub(crate) async fn me(&self, access_token: &str) -> Result<UserMeView, UserSessionError> {
        Ok(UserMeView::from(&self.validate_access(access_token).await?))
    }

    async fn rotate_refresh_token(
        &self,
        token: &str,
        now: i64,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let claims = self
            .tokens
            .decode_refresh(token, now)
            .map_err(|_| UserSessionError::Invalid)?;
        let new_idle = now
            .checked_add(REFRESH_IDLE_SEC)
            .ok_or(UserSessionError::Unavailable)?;
        let rotated = UserSessionRepository::rotate_refresh(
            &self.database,
            claims.user_id,
            claims.session_id,
            &claims.refresh_jti,
            claims.refresh_generation,
            &claims.credential_epoch,
            self.tokens.key_id(),
            Uuid::new_v4().to_string(),
            now,
            new_idle.min(claims.expires_at),
        )
        .await
        .map_err(map_session_error)?;
        match rotated {
            RefreshRotation::Rotated(session) => self.issue_pair(&session, now),
            RefreshRotation::ReplayRevoked => Err(UserSessionError::Replay),
            RefreshRotation::Invalid => Err(UserSessionError::Invalid),
        }
    }

    /// Used for explicit refresh testing and any trusted server-side refresh
    /// holder. The browser never receives this token.
    pub(crate) async fn refresh_with_token(
        &self,
        token: &str,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        self.rotate_refresh_token(token, (self.now)()).await
    }

    pub(crate) async fn access_for_mediator(
        &self,
        mediator_token: &str,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let now = (self.now)();
        let mediator = self
            .tokens
            .decode_mediator(mediator_token, now)
            .map_err(|_| UserSessionError::Invalid)?;
        let flight = (mediator.session_id as usize) % self.refresh_flights.len();
        let _flight = self.refresh_flights[flight].lock().await;
        UserSessionRepository::validate_context(
            &self.database,
            mediator.user_id,
            mediator.session_id,
            &mediator.credential_epoch,
            self.tokens.key_id(),
            now,
        )
        .await
        .map_err(map_session_error)?
        .ok_or(UserSessionError::Invalid)?;
        let current =
            UserSessionRepository::get_owned(&self.database, mediator.user_id, mediator.session_id)
                .await
                .map_err(map_session_error)?
                .ok_or(UserSessionError::Invalid)?;
        let refresh = self
            .tokens
            .issue_refresh(
                current.user_id,
                current.id,
                &current.current_refresh_jti,
                current.refresh_generation,
                &current.credential_epoch,
                current.last_rotated_at,
                current.absolute_expires_at,
            )
            .map_err(|_| UserSessionError::Unavailable)?;
        self.rotate_refresh_token(&refresh, now).await
    }

    pub(crate) async fn logout(&self, access_token: &str) -> Result<(), UserSessionError> {
        let context = self.validate_access(access_token).await?;
        let revoked = UserSessionRepository::revoke_one(
            &self.database,
            context.user_id,
            context.session_id,
            &context.credential_epoch,
            (self.now)(),
            "logout",
        )
        .await
        .map_err(map_session_error)?;
        if revoked {
            Ok(())
        } else {
            Err(UserSessionError::Invalid)
        }
    }

    pub(crate) async fn logout_all_user_after_reauth(
        &self,
        access_token: &str,
        approval: &UserReauthEvidence,
    ) -> Result<usize, UserSessionError> {
        let service = self.clone();
        let access_token = access_token.to_owned();
        let approval = approval.clone();
        tokio::spawn(async move { service.logout_all_owned(&access_token, &approval).await })
            .await
            .unwrap_or(Err(UserSessionError::OutcomeUnknown))
    }

    async fn logout_all_owned(
        &self,
        access_token: &str,
        approval: &UserReauthEvidence,
    ) -> Result<usize, UserSessionError> {
        let context = self.validate_access(access_token).await?;
        if !approval.matches(&context, UserReauthScope::LogoutAll, (self.now)()) {
            return Err(UserSessionError::Forbidden);
        }
        let identity = SelfSecurityIdentity::from_context(&context, OperationKind::SelfLogoutAll)?;
        let source = identity.prepare(
            &self.operation_audit,
            OperationKind::SelfLogoutAll,
            None,
            false,
            false,
        )?;
        let revoked = self
            .personal_repository_result(
                &identity,
                OperationKind::SelfLogoutAll,
                UserSessionRepository::revoke_self_sessions(
                    &self.database,
                    context.user_id,
                    context.session_id,
                    context.credential_epoch,
                    (self.now)(),
                    source.clone(),
                )
                .await,
            )
            .await
            .map_err(map_session_error)?;
        self.personal_security_synchronized(&source).await;
        Ok(revoked)
    }

    pub(crate) async fn change_own_password(
        &self,
        access_token: &str,
        current_password: &str,
        next_password: &str,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        self.change_own_password_after_reauth(access_token, current_password, next_password, None)
            .await
    }

    pub(crate) async fn change_own_password_after_reauth(
        &self,
        access_token: &str,
        current_password: &str,
        next_password: &str,
        approval: Option<UserReauthEvidence>,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let service = self.clone();
        let access_token = access_token.to_owned();
        let current_password = Zeroizing::new(current_password.to_owned());
        let next_password = Zeroizing::new(next_password.to_owned());
        tokio::spawn(async move {
            service
                .change_own_password_owned(&access_token, current_password, next_password, approval)
                .await
        })
        .await
        .unwrap_or(Err(UserSessionError::OutcomeUnknown))
    }

    async fn change_own_password_owned(
        &self,
        access_token: &str,
        current_password: Zeroizing<String>,
        next_password: Zeroizing<String>,
        approval: Option<UserReauthEvidence>,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let context = self.validate_access(access_token).await?;
        if (context.role == UserRole::Admin
            || self.user_totp_enabled(context.user_id).await?
            || approval.is_some())
            && !approval.as_ref().is_some_and(|value| {
                value.matches(&context, UserReauthScope::ChangePassword, (self.now)())
            })
        {
            return Err(UserSessionError::SecondFactorRequired);
        }
        let normalized = normalize_password_change(&current_password, &next_password)
            .map_err(|_| UserSessionError::PasswordPolicy)?;
        let current = UserAuthRepository::load(&self.database, context.user_id)
            .await
            .map_err(map_credential_error)?;
        let verifier = current
            .password_verifier()
            .ok_or(UserSessionError::Invalid)?;
        match self
            .password_engine
            .verify(
                normalize_password(&current_password).map_err(|_| UserSessionError::Invalid)?,
                Zeroizing::new(verifier.to_owned()),
            )
            .await
        {
            Ok(()) => {}
            Err(PasswordOperationError::Busy) => return Err(UserSessionError::Busy),
            Err(PasswordOperationError::IncorrectPassword) => {
                return Err(UserSessionError::Invalid);
            }
            Err(_) => return Err(UserSessionError::Unavailable),
        }
        let new_verifier =
            self.password_engine
                .hash(normalized)
                .await
                .map_err(|error| match error {
                    PasswordOperationError::Busy => UserSessionError::Busy,
                    _ => UserSessionError::Unavailable,
                })?;
        let now = (self.now)();
        let (idle, absolute) = self.session_times(now)?;
        let new_epoch = Uuid::new_v4().to_string();
        let new_session = self.new_session(idle, absolute);
        let identity =
            SelfSecurityIdentity::from_context(&context, OperationKind::SelfPasswordChange)?;
        let source = identity.prepare(
            &self.operation_audit,
            OperationKind::SelfPasswordChange,
            Some(current.credential_revision().saturating_add(1)),
            true,
            false,
        )?;
        let changed = self
            .personal_repository_result(
                &identity,
                OperationKind::SelfPasswordChange,
                UserAuthRepository::change_own_password_with_audit_source(
                    &self.database,
                    context.user_id,
                    context.session_id,
                    current.credential_revision(),
                    new_verifier.to_string(),
                    new_epoch,
                    now,
                    new_session,
                    source.clone(),
                )
                .await,
            )
            .await
            .map_err(map_credential_error)?;
        self.invalidate_replaced_approvals(context.user_id, &context.credential_epoch);
        self.invalidate_replaced_totp_challenges(context.user_id, &context.credential_epoch);
        self.personal_security_synchronized(&source).await;
        let session =
            UserSessionRepository::get_owned(&self.database, context.user_id, changed.session_id)
                .await
                .map_err(|_| UserSessionError::OutcomeUnknown)?
                .ok_or(UserSessionError::OutcomeUnknown)?;
        self.issue_pair(&session, now)
            .map_err(|_| UserSessionError::OutcomeUnknown)
    }

    pub(crate) async fn cleanup_expired_sessions(&self) -> Result<usize, UserSessionError> {
        UserSessionRepository::cleanup_expired(&self.database, (self.now)())
            .await
            .map_err(map_session_error)
    }
}
