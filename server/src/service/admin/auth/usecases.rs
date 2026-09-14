use super::*;

impl ManagerAuthService {
    pub fn bootstrap_status(&self) -> Result<BootstrapStatus, BootstrapStatusError> {
        match self.snapshot() {
            ManagerCredentialSnapshot::Uninitialized => Ok(BootstrapStatus::Uninitialized),
            ManagerCredentialSnapshot::Ready(_) => Ok(BootstrapStatus::Ready),
            ManagerCredentialSnapshot::Unavailable(_) => Err(BootstrapStatusError::Unavailable),
        }
    }

    pub async fn bootstrap(&self, password: &str) -> Result<AuthTokenPair, BootstrapError> {
        let service = self.clone();
        let password = Zeroizing::new(password.to_string());
        await_cancellation_safe(async move { service.bootstrap_owned(password.as_str()).await })
            .await
            .unwrap_or(Err(BootstrapError::Unavailable))
    }

    async fn bootstrap_owned(&self, password: &str) -> Result<AuthTokenPair, BootstrapError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| BootstrapError::Busy)?;
        match self.snapshot() {
            ManagerCredentialSnapshot::Uninitialized => {}
            ManagerCredentialSnapshot::Ready(_) => {
                self.log_bootstrap_rejected("already_initialized");
                return Err(BootstrapError::AlreadyInitialized);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                self.log_bootstrap_rejected("snapshot_unavailable");
                return Err(BootstrapError::Unavailable);
            }
        }
        self.ensure_session_registry_ready()
            .map_err(|_| BootstrapError::Unavailable)?;

        let password = normalize_password(password).map_err(BootstrapError::PasswordPolicy)?;
        let verifier = self
            .password_engine
            .hash(password)
            .await
            .map_err(map_bootstrap_password_error)?;
        let now = self.now();
        let epoch = Uuid::new_v4();
        let refresh_jti = generate_token_jti();
        let absolute_expires_at = now + REFRESH_TOKEN_ISSUE_SEC;
        let idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(absolute_expires_at);
        let mutation = ManagerCredential::bootstrap_with_session(
            &self.database,
            NewManagerCredential {
                password_verifier: verifier.to_string(),
                credential_epoch: epoch.to_string(),
                now,
            },
            new_session(
                &refresh_jti,
                &epoch,
                now,
                idle_expires_at,
                absolute_expires_at,
            ),
            "credential_bootstrap",
        )
        .await
        .map_err(map_bootstrap_repository_error)?;
        #[cfg(test)]
        let publication_gate = self.wait_before_publication_for_test().await;
        let ready = self.install_ready_snapshot(mutation.credential)?;
        let mut pair = issue_token_pair(
            &mutation.session,
            &refresh_jti,
            ready.credential_epoch(),
            now,
            absolute_expires_at,
        );
        pair.reauth = Some(ManagerSecretGovernanceReauth::new(
            ManagerReauthEvidence::Password,
            now,
        ));
        self.replace_sessions_with(&mutation.session, &pair);

        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.bootstrap_succeeded",
                &[
                    ("login_instance_id", Some(mutation.session.id.to_string())),
                    (
                        "revoked_sessions",
                        Some(mutation.revoked_sessions.to_string()),
                    ),
                ],
            )
        );
        #[cfg(test)]
        if let Some(gate) = publication_gate {
            gate.completed.notify_one();
        }
        Ok(pair)
    }

    pub async fn login(
        &self,
        source: IpAddr,
        submitted_password: &str,
    ) -> Result<AuthTokenPair, LoginError> {
        match self.login_password(source, submitted_password).await {
            Ok(LoginPasswordResult::Authenticated(tokens)) => Ok(tokens),
            Ok(LoginPasswordResult::TotpRequired(_)) => Err(LoginError::Unavailable),
            Err(error) => Err(map_login_password_error(error)),
        }
    }

    pub async fn login_password(
        &self,
        source: IpAddr,
        submitted_password: &str,
    ) -> Result<LoginPasswordResult, LoginPasswordError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| LoginPasswordError::Busy)?;
        let now = self.now();
        self.ensure_session_registry_ready()
            .map_err(|_| LoginPasswordError::Unavailable)?;
        if let Some(retry_after) = self.source_retry_after(source, now) {
            self.log_login_rejected("source_rate_limited");
            return Err(LoginPasswordError::SourceRateLimited { retry_after });
        }

        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(LoginPasswordError::Uninitialized);
            }
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(LoginPasswordError::Unavailable);
            }
        };
        let password = match normalize_password(submitted_password) {
            Ok(password) => password,
            Err(_) => {
                self.log_login_rejected("invalid_password");
                return Err(LoginPasswordError::InvalidPassword);
            }
        };
        self.reserve_global_verification(now)
            .map_err(map_login_error_to_password_error)?;
        match self
            .password_engine
            .verify(password, ready.password_verifier())
            .await
        {
            Ok(()) => {}
            Err(PasswordOperationError::IncorrectPassword) => {
                self.record_login_failure(source, now);
                self.log_login_rejected("invalid_password");
                return Err(LoginPasswordError::InvalidPassword);
            }
            Err(PasswordOperationError::Busy) => {
                self.release_global_verification(now);
                return Err(LoginPasswordError::Busy);
            }
            Err(PasswordOperationError::InvalidVerifier | PasswordOperationError::Runtime) => {
                self.mark_unavailable(CredentialUnavailableReason::InvalidVerifier);
                return Err(LoginPasswordError::Unavailable);
            }
        }
        self.clear_login_failures(source);

        match ready.totp() {
            ManagerTotpState::Disabled => self
                .create_login_session(&ready, now, ManagerReauthEvidence::Password)
                .await
                .map(LoginPasswordResult::Authenticated)
                .map_err(|_| LoginPasswordError::Storage),
            ManagerTotpState::Enabled(_) => {
                let challenge =
                    self.create_login_totp_challenge(ready.credential_epoch(), source, now)?;
                Ok(LoginPasswordResult::TotpRequired(challenge))
            }
            ManagerTotpState::Unavailable { .. } => {
                self.log_login_rejected("manager_totp_unavailable");
                Err(LoginPasswordError::ManagerTotpUnavailable)
            }
        }
    }

    pub async fn login_totp(
        &self,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<AuthTokenPair, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        self.ensure_session_registry_ready()
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        let now = self.now();
        self.validate_login_totp_challenge(challenge, ready.credential_epoch(), source, now)?;

        if let Err(error) = self.verify_active_totp(&ready, source, code, now).await {
            if counts_challenge_attempt(error) {
                self.record_login_challenge_failure(challenge)?;
            }
            return Err(error);
        }
        self.remove_login_challenge(challenge);
        self.create_login_session(&ready, now, ManagerReauthEvidence::Totp)
            .await
    }

    pub fn totp_status(&self) -> Result<ManagerTotpPublicState, ManagerTotpVerificationError> {
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        Ok(public_totp_state(ready.totp()))
    }

    pub async fn verify_sensitive_totp(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        code: Option<&str>,
    ) -> Result<ManagerTotpSensitiveVerification, ManagerTotpVerificationError> {
        self.validate_access_context(auth_context)
            .map_err(map_access_to_totp_error)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        match ready.totp() {
            ManagerTotpState::Disabled => Ok(ManagerTotpSensitiveVerification::Disabled),
            ManagerTotpState::Enabled(_) => {
                let code = code.ok_or(ManagerTotpVerificationError::Required)?;
                self.verify_active_totp(&ready, source, code, self.now())
                    .await?;
                Ok(ManagerTotpSensitiveVerification::Verified)
            }
            ManagerTotpState::Unavailable { .. } => Err(ManagerTotpVerificationError::Unavailable),
        }
    }

    pub async fn reauthenticate_secret_governance(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        credential: ManagerReauthCredential<'_>,
    ) -> Result<ManagerSecretGovernanceReauth, ManagerTotpVerificationError> {
        self.validate_access_context(auth_context)
            .map_err(map_access_to_totp_error)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() == auth_context.credential_epoch =>
            {
                ready
            }
            ManagerCredentialSnapshot::Ready(_) | ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };

        let evidence = match (ready.totp(), credential) {
            (ManagerTotpState::Disabled, ManagerReauthCredential::Password(password)) => {
                self.verify_current_password(&ready, source, password)
                    .await?;
                ManagerReauthEvidence::Password
            }
            (ManagerTotpState::Enabled(_), ManagerReauthCredential::Totp(code)) => {
                self.verify_active_totp(&ready, source, code, self.now())
                    .await?;
                ManagerReauthEvidence::Totp
            }
            (ManagerTotpState::Unavailable { .. }, _) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
            (ManagerTotpState::Disabled, ManagerReauthCredential::Totp(_))
            | (ManagerTotpState::Enabled(_), ManagerReauthCredential::Password(_)) => {
                return Err(ManagerTotpVerificationError::ReauthMethodChanged);
            }
        };

        let grant = ManagerSecretGovernanceReauth::new(evidence, self.now());
        self.install_secret_governance_reauth(auth_context, grant)?;
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.secret_governance_reauthenticated",
                &[
                    (
                        "login_instance_id",
                        Some(auth_context.login_instance_id.to_string()),
                    ),
                    ("method", Some(evidence.as_str().to_string())),
                    ("verified_until", Some(grant.verified_until.to_string())),
                ],
            )
        );
        Ok(grant)
    }

    pub fn authorize_secret_governance(
        &self,
        auth_context: &ManagerAuthContext,
    ) -> Result<ManagerSecretGovernanceReauth, ManagerTotpVerificationError> {
        self.validate_access_context(auth_context)
            .map_err(map_access_to_totp_error)?;
        match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() == auth_context.credential_epoch =>
            {
                if matches!(ready.totp(), ManagerTotpState::Unavailable { .. }) {
                    return Err(ManagerTotpVerificationError::Unavailable);
                }
            }
            ManagerCredentialSnapshot::Ready(_) | ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        }
        self.secret_governance_reauth_for_context(auth_context, self.now())
    }

    pub fn secret_governance_reauth_for_session(
        &self,
        login_instance_id: i64,
        credential_epoch: Uuid,
    ) -> Result<Option<ManagerSecretGovernanceReauth>, AccessTokenError> {
        let now = self.now();
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let SessionRegistryState::Ready(sessions) = &mut *registry else {
            return Err(AccessTokenError::Unavailable);
        };
        let Some(session) = sessions.get_mut(&login_instance_id) else {
            return Err(AccessTokenError::Invalid);
        };
        if session.expires_at <= now {
            sessions.remove(&login_instance_id);
            return Err(AccessTokenError::Invalid);
        }
        if session.credential_epoch != credential_epoch {
            return Err(AccessTokenError::Invalid);
        }
        let reauth = session
            .secret_governance_reauth
            .filter(|reauth| reauth.verified_until > now);
        session.secret_governance_reauth = reauth;
        Ok(reauth)
    }

    pub async fn start_totp_enrollment(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        if !matches!(ready.totp(), ManagerTotpState::Disabled) {
            return Err(ManagerTotpVerificationError::StateConflict);
        }
        self.verify_current_password(&ready, source, current_password)
            .await?;
        self.create_setup_totp_challenge(
            ManagerTotpSetupAction::Enroll,
            auth_context.login_instance_id,
            ready.credential_epoch(),
            source,
            self.now(),
        )
    }

    pub async fn confirm_totp_enrollment(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let service = self.clone();
        let auth_context = auth_context.clone();
        let code = Zeroizing::new(code.to_string());
        await_cancellation_safe(async move {
            service
                .confirm_totp_enrollment_owned(&auth_context, source, challenge, code.as_str())
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn confirm_totp_enrollment_owned(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        if !matches!(ready.totp(), ManagerTotpState::Disabled) {
            return Err(ManagerTotpVerificationError::StateConflict);
        }
        let now = self.now();
        let (manual_secret, matched_step) = self.verify_setup_totp_challenge(
            challenge,
            ManagerTotpSetupAction::Enroll,
            auth_context.login_instance_id,
            ready.credential_epoch(),
            source,
            code,
            None,
            now,
        )?;
        self.complete_totp_install(
            &ready,
            ExpectedManagerTotpState::Disabled,
            manual_secret,
            matched_step,
            now,
            ManagerReauthEvidence::PasswordTotp,
            "totp_enrolled",
            "manager.auth.totp_enrolled",
        )
        .await
    }

    pub async fn start_totp_replacement(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
        current_totp_code: &str,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        if !matches!(ready.totp(), ManagerTotpState::Enabled(_)) {
            return match ready.totp() {
                ManagerTotpState::Unavailable { .. } => {
                    Err(ManagerTotpVerificationError::Unavailable)
                }
                _ => Err(ManagerTotpVerificationError::StateConflict),
            };
        }
        self.verify_current_password(&ready, source, current_password)
            .await?;
        self.verify_active_totp(&ready, source, current_totp_code, self.now())
            .await?;
        self.create_setup_totp_challenge(
            ManagerTotpSetupAction::Replace,
            auth_context.login_instance_id,
            ready.credential_epoch(),
            source,
            self.now(),
        )
    }

    pub async fn confirm_totp_replacement(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let service = self.clone();
        let auth_context = auth_context.clone();
        let code = Zeroizing::new(code.to_string());
        await_cancellation_safe(async move {
            service
                .confirm_totp_replacement_owned(&auth_context, source, challenge, code.as_str())
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn confirm_totp_replacement_owned(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        let last_accepted_step = match ready.totp() {
            ManagerTotpState::Enabled(totp) => totp.last_accepted_step(),
            ManagerTotpState::Unavailable { .. } => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
            ManagerTotpState::Disabled => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
        };
        let now = self.now();
        let (manual_secret, matched_step) = self.verify_setup_totp_challenge(
            challenge,
            ManagerTotpSetupAction::Replace,
            auth_context.login_instance_id,
            ready.credential_epoch(),
            source,
            code,
            Some(last_accepted_step),
            now,
        )?;
        self.complete_totp_install(
            &ready,
            ExpectedManagerTotpState::Enabled,
            manual_secret,
            matched_step,
            now,
            ManagerReauthEvidence::PasswordTotp,
            "totp_replaced",
            "manager.auth.totp_replaced",
        )
        .await
    }

    pub async fn disable_totp(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
        current_totp_code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let service = self.clone();
        let auth_context = auth_context.clone();
        let current_password = Zeroizing::new(current_password.to_string());
        let current_totp_code = Zeroizing::new(current_totp_code.to_string());
        await_cancellation_safe(async move {
            service
                .disable_totp_owned(
                    &auth_context,
                    source,
                    current_password.as_str(),
                    current_totp_code.as_str(),
                )
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn disable_totp_owned(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
        current_totp_code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        match ready.totp() {
            ManagerTotpState::Enabled(_) => {}
            ManagerTotpState::Unavailable { .. } => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
            ManagerTotpState::Disabled => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
        }
        self.verify_current_password(&ready, source, current_password)
            .await?;
        self.verify_active_totp(&ready, source, current_totp_code, self.now())
            .await?;

        let now = self.now();
        let new_epoch = Uuid::new_v4();
        let refresh_jti = generate_token_jti();
        let absolute_expires_at = now + REFRESH_TOKEN_ISSUE_SEC;
        let idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(absolute_expires_at);
        let mutation = ManagerCredential::disable_totp_with_session(
            &self.database,
            &ready.credential_epoch().to_string(),
            &new_epoch.to_string(),
            new_session(
                &refresh_jti,
                &new_epoch,
                now,
                idle_expires_at,
                absolute_expires_at,
            ),
            now,
            "totp_disabled",
        )
        .await
        .map_err(map_totp_repository_error)?;
        let installed = self
            .install_ready_snapshot(mutation.credential)
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        if !matches!(installed.totp(), ManagerTotpState::Disabled) {
            return Err(ManagerTotpVerificationError::Unavailable);
        }
        let mut tokens = issue_token_pair(
            &mutation.session,
            &refresh_jti,
            installed.credential_epoch(),
            now,
            absolute_expires_at,
        );
        tokens.reauth = Some(ManagerSecretGovernanceReauth::new(
            ManagerReauthEvidence::PasswordTotp,
            now,
        ));
        self.replace_sessions_with(&mutation.session, &tokens);
        self.clear_all_totp_challenges();
        self.log_totp_lifecycle(
            "manager.auth.totp_disabled",
            mutation.session.id,
            mutation.revoked_sessions,
        );
        Ok(ManagerTotpLifecycleResult {
            tokens,
            state: ManagerTotpPublicState::Disabled,
            recovery_codes: None,
            revoked_sessions: mutation.revoked_sessions,
        })
    }

    pub async fn start_totp_recovery(
        &self,
        source: IpAddr,
        submitted_password: &str,
        submitted_recovery_code: &str,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let service = self.clone();
        let submitted_password = Zeroizing::new(submitted_password.to_string());
        let submitted_recovery_code = Zeroizing::new(submitted_recovery_code.to_string());
        await_cancellation_safe(async move {
            service
                .start_totp_recovery_owned(
                    source,
                    submitted_password.as_str(),
                    submitted_recovery_code.as_str(),
                )
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn start_totp_recovery_owned(
        &self,
        source: IpAddr,
        submitted_password: &str,
        submitted_recovery_code: &str,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::RecoveryCredentialsInvalid);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        if matches!(ready.totp(), ManagerTotpState::Disabled) {
            return Err(ManagerTotpVerificationError::RecoveryCredentialsInvalid);
        }
        self.verify_recovery_password(&ready, source, submitted_password)
            .await?;

        let normalized = normalize_manager_totp_recovery_code(submitted_recovery_code).ok();
        let recovery_row = match normalized.as_ref() {
            Some((code_id, _)) => ManagerTotpRecoveryCode::load_by_code_id(&self.database, code_id)
                .await
                .map_err(|_| ManagerTotpVerificationError::Storage)?,
            None => None,
        };
        let verifier = recovery_row
            .as_ref()
            .map(|row| row.code_verifier.as_str())
            .unwrap_or(DUMMY_RECOVERY_CODE_VERIFIER);
        let candidate = normalized
            .as_ref()
            .map(|(_, normalized)| Zeroizing::new(normalized.to_string()))
            .unwrap_or_else(|| Zeroizing::new(DUMMY_RECOVERY_CODE.to_string()));
        let now = self.now();
        self.precheck_totp_source(source, now)?;
        self.reserve_totp_global_verification(now)?;
        let verification = self
            .password_engine
            .verify(candidate, Zeroizing::new(verifier.to_string()))
            .await;
        match verification {
            Ok(()) if recovery_row.is_some() => {}
            Ok(()) | Err(PasswordOperationError::IncorrectPassword) => {
                self.record_totp_failure(source, now);
                self.log_totp_rejected("recovery_credentials_invalid", None);
                return Err(ManagerTotpVerificationError::RecoveryCredentialsInvalid);
            }
            Err(PasswordOperationError::Busy) => {
                self.release_totp_global_verification(now);
                return Err(ManagerTotpVerificationError::Busy);
            }
            Err(PasswordOperationError::InvalidVerifier) => {
                self.record_totp_failure(source, now);
                self.log_totp_rejected("recovery_credentials_invalid", None);
                return Err(ManagerTotpVerificationError::RecoveryCredentialsInvalid);
            }
            Err(PasswordOperationError::Runtime) => {
                return Err(ManagerTotpVerificationError::Storage);
            }
        }

        let provisioning = generate_manager_totp_provisioning()
            .map_err(|_| ManagerTotpVerificationError::Storage)?;
        let recovery_row =
            recovery_row.expect("successful recovery verification requires a repository row");
        let mutation = ManagerCredential::consume_recovery_code_and_revoke_sessions(
            &self.database,
            &ready.credential_epoch().to_string(),
            &recovery_row.code_id,
            &recovery_row.code_verifier,
            now,
            "totp_recovery_started",
        )
        .await
        .map_err(|error| match error {
            ManagerCredentialRepositoryError::RecoveryCodeConflict => {
                ManagerTotpVerificationError::RecoveryCredentialsInvalid
            }
            other => map_totp_repository_error(other),
        })?;
        let setup = self.create_recovery_totp_challenge(
            ready.credential_epoch(),
            source,
            now,
            &provisioning,
        )?;
        self.clear_sessions();
        self.clear_login_failures(source);
        self.clear_totp_failures(source);
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.totp_recovery_started",
                &[(
                    "revoked_sessions",
                    Some(mutation.revoked_sessions.to_string()),
                )],
            )
        );
        Ok(setup)
    }

    pub async fn confirm_totp_recovery(
        &self,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let service = self.clone();
        let code = Zeroizing::new(code.to_string());
        await_cancellation_safe(async move {
            service
                .confirm_totp_recovery_owned(source, challenge, code.as_str())
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn confirm_totp_recovery_owned(
        &self,
        source: IpAddr,
        challenge: Uuid,
        code: &str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        let last_accepted_step = match ready.totp() {
            ManagerTotpState::Enabled(totp) => totp.last_accepted_step(),
            ManagerTotpState::Unavailable { .. } => ManagerCredential::load(&self.database)
                .await
                .map_err(|_| ManagerTotpVerificationError::Storage)?
                .and_then(|credential| credential.totp_last_accepted_step)
                .ok_or(ManagerTotpVerificationError::StateConflict)?,
            ManagerTotpState::Disabled => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
        };
        let now = self.now();
        let (manual_secret, matched_step) = self.verify_recovery_totp_challenge(
            challenge,
            ready.credential_epoch(),
            source,
            code,
            last_accepted_step,
            now,
        )?;
        self.complete_totp_install(
            &ready,
            ExpectedManagerTotpState::Enabled,
            manual_secret,
            matched_step,
            now,
            ManagerReauthEvidence::RecoveryTotp,
            "totp_recovery_completed",
            "manager.auth.totp_recovery_completed",
        )
        .await
    }

    pub async fn rotate_password(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        totp_code: Option<&str>,
        current_password: &str,
        new_password: &str,
    ) -> Result<AuthTokenPair, RotatePasswordError> {
        let service = self.clone();
        let auth_context = auth_context.clone();
        let totp_code = totp_code.map(|code| Zeroizing::new(code.to_string()));
        let current_password = Zeroizing::new(current_password.to_string());
        let new_password = Zeroizing::new(new_password.to_string());
        await_cancellation_safe(async move {
            service
                .rotate_password_owned(
                    &auth_context,
                    source,
                    totp_code.as_ref().map(|code| code.as_str()),
                    current_password.as_str(),
                    new_password.as_str(),
                )
                .await
        })
        .await
        .unwrap_or(Err(RotatePasswordError::Unavailable))
    }

    async fn rotate_password_owned(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        totp_code: Option<&str>,
        current_password: &str,
        new_password: &str,
    ) -> Result<AuthTokenPair, RotatePasswordError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| RotatePasswordError::Busy)?;
        self.ensure_session_registry_ready()
            .map_err(|_| RotatePasswordError::Unavailable)?;
        let ready = match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) => ready,
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(RotatePasswordError::EpochConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(RotatePasswordError::Unavailable);
            }
        };
        if auth_context.credential_epoch != ready.credential_epoch() {
            return Err(RotatePasswordError::EpochConflict);
        }

        let current_password = normalize_password(current_password)
            .map_err(|_| RotatePasswordError::InvalidCurrentPassword)?;
        let new_password =
            normalize_password(new_password).map_err(RotatePasswordError::PasswordPolicy)?;
        if current_password.as_str() == new_password.as_str() {
            return Err(RotatePasswordError::SamePassword);
        }

        match self
            .password_engine
            .verify(current_password, ready.password_verifier())
            .await
        {
            Ok(()) => {}
            Err(PasswordOperationError::IncorrectPassword) => {
                return Err(RotatePasswordError::InvalidCurrentPassword);
            }
            Err(PasswordOperationError::Busy) => return Err(RotatePasswordError::Busy),
            Err(_) => {
                self.mark_unavailable(CredentialUnavailableReason::InvalidVerifier);
                return Err(RotatePasswordError::Unavailable);
            }
        }
        self.verify_sensitive_totp(auth_context, source, totp_code)
            .await
            .map_err(RotatePasswordError::Totp)?;
        let verifier = self
            .password_engine
            .hash(new_password)
            .await
            .map_err(map_rotate_password_error)?;
        let now = self.now();
        let new_epoch = Uuid::new_v4();
        let refresh_jti = generate_token_jti();
        let absolute_expires_at = now + REFRESH_TOKEN_ISSUE_SEC;
        let idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(absolute_expires_at);
        let mutation = ManagerCredential::rotate_with_session(
            &self.database,
            &ready.credential_epoch().to_string(),
            RotatedManagerCredential {
                password_verifier: verifier.to_string(),
                credential_epoch: new_epoch.to_string(),
                now,
            },
            new_session(
                &refresh_jti,
                &new_epoch,
                now,
                idle_expires_at,
                absolute_expires_at,
            ),
            "credential_rotated",
        )
        .await
        .map_err(map_rotate_repository_error)?;
        #[cfg(test)]
        let publication_gate = self.wait_before_publication_for_test().await;
        let installed = self
            .install_ready_snapshot(mutation.credential)
            .map_err(|_| RotatePasswordError::Unavailable)?;
        let evidence = match ready.totp() {
            ManagerTotpState::Disabled => ManagerReauthEvidence::Password,
            ManagerTotpState::Enabled(_) => ManagerReauthEvidence::PasswordTotp,
            ManagerTotpState::Unavailable { .. } => {
                return Err(RotatePasswordError::Unavailable);
            }
        };
        let mut pair = issue_token_pair(
            &mutation.session,
            &refresh_jti,
            installed.credential_epoch(),
            now,
            absolute_expires_at,
        );
        pair.reauth = Some(ManagerSecretGovernanceReauth::new(evidence, now));
        self.replace_sessions_with(&mutation.session, &pair);

        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.password_rotated",
                &[
                    ("login_instance_id", Some(mutation.session.id.to_string())),
                    (
                        "revoked_sessions",
                        Some(mutation.revoked_sessions.to_string()),
                    ),
                ],
            )
        );
        #[cfg(test)]
        if let Some(gate) = publication_gate {
            gate.completed.notify_one();
        }
        Ok(pair)
    }
}
