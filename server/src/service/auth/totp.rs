use std::{net::IpAddr, sync::Arc};

use cyder_database::user_auth::{
    CompleteTotpSetupInput, DisableTotpInput, NewRecoveryCode, UserAuthRepository,
    UserRecoveryRepository, UserSessionRepository, UserTotpRepository,
};
use cyder_domain::auth::{
    generate_manager_totp_provisioning, generate_manager_totp_recovery_codes,
    match_manager_totp_step, normalize_manager_totp_recovery_code, normalize_password,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::service::secret_encryption::{EncryptedSecret, SecretDomain, SensitiveSecret};

use super::{
    AdminReauthEvidence, AdminReauthScope, AuthService, PasswordAuthenticatedUser,
    password::PasswordOperationError,
    sessions::{UserAuthTokenPair, UserSessionError},
};

const CHALLENGE_TTL_SEC: i64 = 5 * 60;
const CHALLENGE_ATTEMPT_LIMIT: u8 = 5;
const CHALLENGE_CAPACITY: usize = 1024;
const DUMMY_RECOVERY_VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AdminTotpChallengeView {
    pub challenge: Uuid,
    pub expires_in: u64,
}

pub(crate) enum AdminReauthCredential<'a> {
    Password(&'a str),
    Totp(&'a str),
}

#[derive(Clone)]
pub(super) struct AdminTotpChallenge {
    pub verified: PasswordAuthenticatedUser,
    pub source: IpAddr,
    pub expires_at: i64,
    pub attempts: u8,
}

pub(super) struct AdminTotpSetupChallenge {
    user_id: i64,
    credential_epoch: String,
    expected_step: Option<i64>,
    current_session_id: Option<i64>,
    source: IpAddr,
    secret: Arc<SensitiveSecret>,
    expires_at: i64,
    attempts: u8,
}

pub(crate) struct UserTotpSetupView {
    pub challenge: Uuid,
    pub manual_secret: SensitiveSecret,
    pub otpauth_uri: SensitiveSecret,
    pub expires_in: u64,
}

impl std::fmt::Debug for UserTotpSetupView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("UserTotpSetupView(<redacted>)")
    }
}

pub(crate) struct UserTotpSetupResult {
    pub tokens: UserAuthTokenPair,
    pub recovery_codes: Vec<SensitiveSecret>,
}

impl std::fmt::Debug for UserTotpSetupResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("UserTotpSetupResult(<redacted>)")
    }
}

impl AuthService {
    pub(crate) async fn admin_totp_status(
        &self,
        access_token: &str,
    ) -> Result<bool, UserSessionError> {
        let context = self.authorize_admin(access_token).await?;
        self.admin_totp_enabled(context.user_id).await
    }

    pub(crate) async fn reauthenticate_admin_ticket(
        &self,
        source: IpAddr,
        access_token: &str,
        scope: AdminReauthScope,
        credential: AdminReauthCredential<'_>,
    ) -> Result<Uuid, UserSessionError> {
        let evidence = self
            .reauthenticate_admin(source, access_token, scope, credential)
            .await?;
        let now = (self.now)();
        let mut approvals = self
            .admin_approvals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        approvals.retain(|_, evidence| evidence.verified_until > now);
        if approvals.len() >= CHALLENGE_CAPACITY {
            return Err(UserSessionError::Busy);
        }
        let ticket = Uuid::new_v4();
        approvals.insert(ticket, evidence);
        Ok(ticket)
    }

    pub(crate) async fn disable_admin_totp(
        &self,
        access_token: &str,
        approval: &AdminReauthEvidence,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let context = self.authorize_admin(access_token).await?;
        let now = (self.now)();
        if !approval.matches(&context, AdminReauthScope::TotpManage, now) {
            return Err(UserSessionError::Forbidden);
        }
        let record = UserTotpRepository::load_admin(&self.database, context.user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?
            .ok_or(UserSessionError::Invalid)?;
        if record.binding_version != "USER_V1" {
            return Err(UserSessionError::Unavailable);
        }
        let (idle, absolute) = self.session_times(now)?;
        let session_id = UserTotpRepository::disable(
            &self.database,
            DisableTotpInput {
                user_id: context.user_id,
                expected_epoch: context.credential_epoch,
                expected_step: record.last_accepted_step,
                current_session_id: context.session_id,
                new_epoch: Uuid::new_v4().to_string(),
                now_sec: now,
                session: self.new_session(idle, absolute),
            },
        )
        .await
        .map_err(|error| match error {
            cyder_database::user_auth::UserTotpRepositoryError::Conflict => {
                UserSessionError::Invalid
            }
            _ => UserSessionError::Unavailable,
        })?;
        let session = UserSessionRepository::get_owned(&self.database, context.user_id, session_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?
            .ok_or(UserSessionError::Unavailable)?;
        self.issue_pair(&session, now)
    }
    fn insert_totp_setup_challenge(
        &self,
        user_id: i64,
        credential_epoch: String,
        expected_step: Option<i64>,
        current_session_id: Option<i64>,
        source: IpAddr,
    ) -> Result<UserTotpSetupView, UserSessionError> {
        let now = (self.now)();
        let expires_at = now
            .checked_add(CHALLENGE_TTL_SEC)
            .ok_or(UserSessionError::Unavailable)?;
        let provisioning =
            generate_manager_totp_provisioning().map_err(|_| UserSessionError::Unavailable)?;
        let challenge = Uuid::new_v4();
        let secret = Arc::new(SensitiveSecret::new(
            provisioning.manual_secret().to_owned(),
        ));
        let mut challenges = self
            .totp_setup_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        challenges
            .retain(|_, state| state.expires_at > now && state.attempts < CHALLENGE_ATTEMPT_LIMIT);
        if challenges.len() >= CHALLENGE_CAPACITY {
            return Err(UserSessionError::Busy);
        }
        challenges.insert(
            challenge,
            AdminTotpSetupChallenge {
                user_id,
                credential_epoch,
                expected_step,
                current_session_id,
                source,
                secret,
                expires_at,
                attempts: 0,
            },
        );
        Ok(UserTotpSetupView {
            challenge,
            manual_secret: SensitiveSecret::new(provisioning.manual_secret().to_owned()),
            otpauth_uri: SensitiveSecret::new(provisioning.otpauth_uri().to_owned()),
            expires_in: CHALLENGE_TTL_SEC as u64,
        })
    }

    pub(crate) async fn begin_admin_totp_setup(
        &self,
        source: IpAddr,
        access_token: &str,
        approval: &AdminReauthEvidence,
    ) -> Result<UserTotpSetupView, UserSessionError> {
        let context = self.authorize_admin(access_token).await?;
        if !approval.matches(&context, AdminReauthScope::TotpManage, (self.now)()) {
            return Err(UserSessionError::Forbidden);
        }
        let record = UserTotpRepository::load_admin(&self.database, context.user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?;
        let expected_step = match record {
            None => None,
            Some(record) if record.binding_version == "USER_V1" => Some(record.last_accepted_step),
            Some(_) => return Err(UserSessionError::Unavailable),
        };
        self.insert_totp_setup_challenge(
            context.user_id,
            context.credential_epoch,
            expected_step,
            Some(context.session_id),
            source,
        )
    }

    pub(crate) async fn start_admin_totp_recovery(
        &self,
        source: IpAddr,
        password: &str,
        recovery_code: &str,
    ) -> Result<UserTotpSetupView, UserSessionError> {
        let verified = self
            .verify_password(source, "admin", password)
            .await
            .map_err(UserSessionError::from)?;
        if !verified.role.is_admin() {
            return Err(UserSessionError::Invalid);
        }
        let record = UserTotpRepository::load_admin(&self.database, verified.user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?
            .ok_or(UserSessionError::Invalid)?;
        if record.binding_version != "USER_V1" && record.binding_version != "LEGACY_MANAGER_V1" {
            return Err(UserSessionError::Unavailable);
        }
        let now = (self.now)();
        self.totp_precheck(source, now)?;
        let normalized = normalize_manager_totp_recovery_code(recovery_code).ok();
        let codes = UserTotpRepository::recovery_codes(&self.database, verified.user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?;
        let row = normalized
            .as_ref()
            .and_then(|(id, _)| codes.into_iter().find(|code| code.code_id == *id));
        let verifier = row
            .as_ref()
            .map_or(DUMMY_RECOVERY_VERIFIER, |row| row.code_verifier.as_str());
        let candidate = normalized.as_ref().map_or_else(
            || Zeroizing::new("INVALID-RECOVERY-CODE".into()),
            |(_, value)| Zeroizing::new(value.to_string()),
        );
        match self
            .password_engine
            .verify(candidate, Zeroizing::new(verifier.to_owned()))
            .await
        {
            Ok(()) if row.is_some() => {}
            Err(PasswordOperationError::Busy) => return Err(UserSessionError::Busy),
            Err(PasswordOperationError::Runtime) => return Err(UserSessionError::Unavailable),
            _ => {
                self.totp_failure(source, now);
                return Err(UserSessionError::Invalid);
            }
        }
        let setup = self.insert_totp_setup_challenge(
            verified.user_id,
            verified.credential_epoch.clone(),
            Some(record.last_accepted_step),
            None,
            source,
        )?;
        let row = row.expect("verified recovery row");
        if let Err(error) = UserRecoveryRepository::consume_and_revoke(
            &self.database,
            verified.user_id,
            &verified.credential_epoch,
            &row.code_id,
            &row.code_verifier,
            now,
        )
        .await
        {
            self.totp_setup_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&setup.challenge);
            return match error {
                cyder_database::user_auth::UserRecoveryRepositoryError::CodeConflict
                | cyder_database::user_auth::UserRecoveryRepositoryError::StateConflict => {
                    self.totp_failure(source, now);
                    Err(UserSessionError::Invalid)
                }
                _ => Err(UserSessionError::Unavailable),
            };
        }
        self.totp_success(source);
        Ok(setup)
    }

    pub(crate) async fn confirm_admin_totp_setup(
        &self,
        source: IpAddr,
        challenge_id: Uuid,
        code: &str,
    ) -> Result<UserTotpSetupResult, UserSessionError> {
        let now = (self.now)();
        self.totp_precheck(source, now)?;
        let (user_id, credential_epoch, expected_step, current_session_id, secret) = {
            let mut challenges = self
                .totp_setup_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(state) = challenges.get_mut(&challenge_id) else {
                return Err(UserSessionError::Invalid);
            };
            if state.expires_at <= now
                || state.source != source
                || state.attempts >= CHALLENGE_ATTEMPT_LIMIT
            {
                challenges.remove(&challenge_id);
                return Err(UserSessionError::Invalid);
            }
            state.attempts += 1;
            (
                state.user_id,
                state.credential_epoch.clone(),
                state.expected_step,
                state.current_session_id,
                Arc::clone(&state.secret),
            )
        };
        let accepted_step = match match_manager_totp_step(secret.expose(), code, now) {
            Ok(Some(step)) => step,
            _ => {
                self.totp_failure(source, now);
                return Err(UserSessionError::Invalid);
            }
        };
        let encrypted = self
            .secret_encryption
            .encrypt_current(SecretDomain::UserTotp(user_id), &secret)
            .map_err(|_| UserSessionError::Unavailable)?;
        let generated = generate_manager_totp_recovery_codes();
        let mut recovery_codes = Vec::with_capacity(generated.len());
        let mut display_codes = Vec::with_capacity(generated.len());
        for code in generated {
            let verifier = self
                .password_engine
                .hash(code.normalized_for_hash())
                .await
                .map_err(|error| match error {
                    PasswordOperationError::Busy => UserSessionError::Busy,
                    _ => UserSessionError::Unavailable,
                })?;
            recovery_codes.push(NewRecoveryCode {
                code_id: code.code_id().to_owned(),
                code_verifier: verifier.to_string(),
            });
            display_codes.push(SensitiveSecret::new(code.display().to_owned()));
        }
        let (idle, absolute) = self.session_times(now)?;
        let session_id = UserTotpRepository::complete_setup(
            &self.database,
            CompleteTotpSetupInput {
                user_id,
                expected_epoch: credential_epoch,
                expected_step,
                current_session_id,
                new_epoch: Uuid::new_v4().to_string(),
                secret_ciphertext: encrypted.ciphertext().to_vec(),
                secret_nonce: encrypted.nonce().to_vec(),
                secret_format_version: encrypted.format_version(),
                secret_key_fingerprint: encrypted.key_fingerprint().as_str().to_owned(),
                accepted_step,
                recovery_codes,
                now_sec: now,
                session: self.new_session(idle, absolute),
            },
        )
        .await
        .map_err(|error| match error {
            cyder_database::user_auth::UserTotpRepositoryError::Conflict => {
                UserSessionError::Invalid
            }
            _ => UserSessionError::Unavailable,
        })?;
        self.totp_setup_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&challenge_id);
        self.totp_success(source);
        let session = UserSessionRepository::get_owned(&self.database, user_id, session_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?
            .ok_or(UserSessionError::Unavailable)?;
        Ok(UserTotpSetupResult {
            tokens: self.issue_pair(&session, now)?,
            recovery_codes: display_codes,
        })
    }

    fn totp_precheck(&self, source: IpAddr, now: i64) -> Result<(), UserSessionError> {
        self.totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .precheck(source, now)
            .map_err(UserSessionError::from)
    }

    fn totp_failure(&self, source: IpAddr, now: i64) {
        self.totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .fail(source, None, now);
    }

    fn totp_success(&self, source: IpAddr) {
        self.totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sources
            .remove(&source);
    }

    pub(super) async fn admin_totp_enabled(&self, user_id: i64) -> Result<bool, UserSessionError> {
        let record = UserTotpRepository::load_admin(&self.database, user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?;
        match record {
            None => Ok(false),
            Some(record) if record.binding_version == "USER_V1" => Ok(true),
            Some(_) => Err(UserSessionError::Unavailable),
        }
    }

    pub(super) fn begin_admin_totp_challenge(
        &self,
        source: IpAddr,
        verified: PasswordAuthenticatedUser,
    ) -> Result<AdminTotpChallengeView, UserSessionError> {
        if !verified.role.is_admin() {
            return Err(UserSessionError::Forbidden);
        }
        let now = (self.now)();
        let expires_at = now
            .checked_add(CHALLENGE_TTL_SEC)
            .ok_or(UserSessionError::Unavailable)?;
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        challenges.retain(|_, challenge| {
            challenge.expires_at > now && challenge.attempts < CHALLENGE_ATTEMPT_LIMIT
        });
        if challenges.len() >= CHALLENGE_CAPACITY {
            return Err(UserSessionError::Busy);
        }
        let challenge = Uuid::new_v4();
        challenges.insert(
            challenge,
            AdminTotpChallenge {
                verified,
                source,
                expires_at,
                attempts: 0,
            },
        );
        Ok(AdminTotpChallengeView {
            challenge,
            expires_in: CHALLENGE_TTL_SEC as u64,
        })
    }

    pub(crate) async fn verify_admin_totp_challenge(
        &self,
        source: IpAddr,
        challenge_id: Uuid,
        code: &str,
    ) -> Result<UserAuthTokenPair, UserSessionError> {
        let now = (self.now)();
        self.totp_precheck(source, now)?;
        let verified = {
            let mut challenges = self
                .totp_challenges
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(challenge) = challenges.get_mut(&challenge_id) else {
                return Err(UserSessionError::Invalid);
            };
            if challenge.expires_at <= now
                || challenge.source != source
                || challenge.attempts >= CHALLENGE_ATTEMPT_LIMIT
            {
                challenges.remove(&challenge_id);
                return Err(UserSessionError::Invalid);
            }
            challenge.attempts += 1;
            challenge.verified.clone()
        };
        if let Err(error) = self
            .verify_admin_totp_step(verified.user_id, &verified.credential_epoch, code, now)
            .await
        {
            if error == UserSessionError::Invalid {
                self.totp_failure(source, now);
            }
            return Err(error);
        }
        self.totp_success(source);
        self.totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&challenge_id);
        self.login_verified_after_second_factor(&verified).await
    }

    async fn verify_admin_totp_step(
        &self,
        user_id: i64,
        epoch: &str,
        code: &str,
        now: i64,
    ) -> Result<(), UserSessionError> {
        let record = UserTotpRepository::load_admin(&self.database, user_id)
            .await
            .map_err(|_| UserSessionError::Unavailable)?
            .ok_or(UserSessionError::Invalid)?;
        if record.binding_version != "USER_V1" {
            return Err(UserSessionError::Unavailable);
        }
        let encrypted = EncryptedSecret::from_parts(
            record.secret_ciphertext,
            record.secret_nonce,
            record.secret_format_version,
            record.secret_key_fingerprint,
        )
        .map_err(|_| UserSessionError::Unavailable)?;
        let secret = self
            .secret_encryption
            .decrypt_current(SecretDomain::UserTotp(user_id), &encrypted)
            .map_err(|_| UserSessionError::Unavailable)?;
        let step = match_manager_totp_step(secret.expose(), code, now)
            .map_err(|_| UserSessionError::Invalid)?
            .filter(|step| *step > record.last_accepted_step)
            .ok_or(UserSessionError::Invalid)?;
        if !UserTotpRepository::accept_step(
            &self.database,
            user_id,
            epoch,
            record.last_accepted_step,
            step,
        )
        .await
        .map_err(|_| UserSessionError::Unavailable)?
        {
            return Err(UserSessionError::Invalid);
        }
        Ok(())
    }

    pub(crate) async fn reauthenticate_admin(
        &self,
        source: IpAddr,
        access_token: &str,
        scope: AdminReauthScope,
        credential: AdminReauthCredential<'_>,
    ) -> Result<AdminReauthEvidence, UserSessionError> {
        let context = self.authorize_admin(access_token).await?;
        let now = (self.now)();
        self.totp_precheck(source, now)?;
        let verification = async {
            match (self.admin_totp_enabled(context.user_id).await?, credential) {
                (true, AdminReauthCredential::Totp(code)) => {
                    self.verify_admin_totp_step(
                        context.user_id,
                        &context.credential_epoch,
                        code,
                        now,
                    )
                    .await?
                }
                (false, AdminReauthCredential::Password(password)) => {
                    let password =
                        normalize_password(password).map_err(|_| UserSessionError::Invalid)?;
                    let current = UserAuthRepository::load(&self.database, context.user_id)
                        .await
                        .map_err(|_| UserSessionError::Unavailable)?;
                    let verifier = current
                        .password_verifier()
                        .ok_or(UserSessionError::Invalid)?;
                    match self
                        .password_engine
                        .verify(password, Zeroizing::new(verifier.to_owned()))
                        .await
                    {
                        Ok(()) => {}
                        Err(PasswordOperationError::Busy) => return Err(UserSessionError::Busy),
                        Err(PasswordOperationError::IncorrectPassword) => {
                            return Err(UserSessionError::Invalid);
                        }
                        Err(_) => return Err(UserSessionError::Unavailable),
                    }
                    if current.credential_epoch() != context.credential_epoch {
                        return Err(UserSessionError::Invalid);
                    }
                }
                _ => return Err(UserSessionError::SecondFactorRequired),
            }
            Ok(())
        }
        .await;
        if let Err(error) = verification {
            if matches!(
                error,
                UserSessionError::Invalid | UserSessionError::SecondFactorRequired
            ) {
                self.totp_failure(source, now);
            }
            return Err(error);
        }
        self.totp_success(source);
        AdminReauthEvidence::after_verified_secondary_factor(&context, scope, now)
            .ok_or(UserSessionError::Unavailable)
    }
}
