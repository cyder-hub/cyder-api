use super::*;

impl ManagerAuthService {
    pub(super) fn ready_for_lifecycle(
        &self,
        auth_context: &ManagerAuthContext,
    ) -> Result<ReadyManagerCredential, ManagerTotpVerificationError> {
        self.ensure_session_registry_ready()
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        self.validate_access_context(auth_context)
            .map_err(map_access_to_totp_error)?;
        match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() == auth_context.credential_epoch =>
            {
                Ok(ready)
            }
            ManagerCredentialSnapshot::Ready(_) | ManagerCredentialSnapshot::Uninitialized => {
                Err(ManagerTotpVerificationError::StateConflict)
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                Err(ManagerTotpVerificationError::Unavailable)
            }
        }
    }

    pub(super) async fn create_login_session(
        &self,
        ready: &ReadyManagerCredential,
        now: i64,
        evidence: ManagerReauthEvidence,
    ) -> Result<AuthTokenPair, ManagerTotpVerificationError> {
        let refresh_jti = generate_token_jti();
        let absolute_expires_at = now + REFRESH_TOKEN_ISSUE_SEC;
        let idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(absolute_expires_at);
        let instance = ManagerAuthInstance::create_instance(
            &self.database,
            refresh_jti.clone(),
            manager_jwt_key_id().to_string(),
            ready.credential_epoch().to_string(),
            now,
            idle_expires_at,
            absolute_expires_at,
        )
        .await
        .map_err(|_| ManagerTotpVerificationError::Storage)?;
        let mut pair = issue_token_pair(
            &instance,
            &refresh_jti,
            ready.credential_epoch(),
            now,
            absolute_expires_at,
        );
        pair.reauth = Some(ManagerSecretGovernanceReauth::new(evidence, now));
        self.insert_session(&instance, &pair);
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.login_succeeded",
                &[("login_instance_id", Some(instance.id.to_string()))],
            )
        );
        Ok(pair)
    }

    pub(super) fn create_login_totp_challenge(
        &self,
        credential_epoch: Uuid,
        source: IpAddr,
        now: i64,
    ) -> Result<ManagerLoginTotpChallenge, LoginPasswordError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        challenges.login.retain(|_, challenge| {
            challenge.credential_epoch != credential_epoch || challenge.source != source
        });
        if challenges.login.len() >= LOGIN_TOTP_CHALLENGE_CAPACITY {
            return Err(LoginPasswordError::Busy);
        }
        let challenge_id = unique_challenge_id(&challenges.login);
        challenges.login.insert(
            challenge_id,
            LoginTotpChallenge {
                credential_epoch,
                source,
                expires_at: now + LOGIN_TOTP_CHALLENGE_TTL_SEC,
                attempts: 0,
            },
        );
        Ok(ManagerLoginTotpChallenge {
            challenge: challenge_id,
            expires_in: LOGIN_TOTP_CHALLENGE_TTL_SEC as u64,
        })
    }

    pub(super) fn validate_login_totp_challenge(
        &self,
        challenge_id: Uuid,
        credential_epoch: Uuid,
        source: IpAddr,
        now: i64,
    ) -> Result<(), ManagerTotpVerificationError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        let challenge = challenges
            .login
            .get(&challenge_id)
            .ok_or(ManagerTotpVerificationError::ChallengeInvalidOrExpired)?;
        if challenge.credential_epoch != credential_epoch || challenge.source != source {
            return Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired);
        }
        Ok(())
    }

    pub(super) fn record_login_challenge_failure(
        &self,
        challenge_id: Uuid,
    ) -> Result<(), ManagerTotpVerificationError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let exhausted = {
            let challenge = challenges
                .login
                .get_mut(&challenge_id)
                .ok_or(ManagerTotpVerificationError::ChallengeInvalidOrExpired)?;
            challenge.attempts = challenge.attempts.saturating_add(1);
            challenge.attempts >= TOTP_CHALLENGE_ATTEMPT_LIMIT
        };
        if exhausted {
            challenges.login.remove(&challenge_id);
            return Err(ManagerTotpVerificationError::ChallengeAttemptsExhausted);
        }
        Ok(())
    }

    pub(super) fn remove_login_challenge(&self, challenge_id: Uuid) {
        self.totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .login
            .remove(&challenge_id);
    }

    pub(super) fn create_setup_totp_challenge(
        &self,
        action: ManagerTotpSetupAction,
        login_instance_id: i64,
        credential_epoch: Uuid,
        source: IpAddr,
        now: i64,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let provisioning = generate_manager_totp_provisioning()
            .map_err(|_| ManagerTotpVerificationError::Storage)?;
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        challenges
            .setup
            .retain(|_, challenge| challenge.login_instance_id != login_instance_id);
        if challenges.setup.len() >= SETUP_TOTP_CHALLENGE_CAPACITY {
            return Err(ManagerTotpVerificationError::Busy);
        }
        let challenge_id = unique_challenge_id(&challenges.setup);
        challenges.setup.insert(
            challenge_id,
            SetupTotpChallenge {
                action,
                login_instance_id,
                credential_epoch,
                source,
                expires_at: now + SETUP_TOTP_CHALLENGE_TTL_SEC,
                attempts: 0,
                manual_secret: SensitiveSecret::new(
                    provisioning.manual_secret().to_unprotected_string(),
                ),
            },
        );
        Ok(ManagerTotpSetup {
            challenge: challenge_id,
            manual_secret: SensitiveSecret::new(
                provisioning.manual_secret().to_unprotected_string(),
            ),
            otpauth_uri: SensitiveSecret::new(provisioning.otpauth_uri().to_unprotected_string()),
            expires_in: SETUP_TOTP_CHALLENGE_TTL_SEC as u64,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn verify_setup_totp_challenge(
        &self,
        challenge_id: Uuid,
        action: ManagerTotpSetupAction,
        login_instance_id: i64,
        credential_epoch: Uuid,
        source: IpAddr,
        code: &str,
        minimum_step: Option<i64>,
        now: i64,
    ) -> Result<(SensitiveSecret, i64), ManagerTotpVerificationError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        let challenge = challenges
            .setup
            .get_mut(&challenge_id)
            .ok_or(ManagerTotpVerificationError::ChallengeInvalidOrExpired)?;
        if challenge.action != action
            || challenge.login_instance_id != login_instance_id
            || challenge.credential_epoch != credential_epoch
            || challenge.source != source
        {
            return Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired);
        }

        let result =
            self.verify_new_totp(&challenge.manual_secret, source, code, minimum_step, now);
        match result {
            Ok(matched_step) => {
                let manual_secret =
                    SensitiveSecret::new(challenge.manual_secret.to_unprotected_string());
                challenges.setup.remove(&challenge_id);
                Ok((manual_secret, matched_step))
            }
            Err(error) if counts_challenge_attempt(error) => {
                challenge.attempts = challenge.attempts.saturating_add(1);
                let exhausted = challenge.attempts >= TOTP_CHALLENGE_ATTEMPT_LIMIT;
                if exhausted {
                    challenges.setup.remove(&challenge_id);
                    Err(ManagerTotpVerificationError::ChallengeAttemptsExhausted)
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn create_recovery_totp_challenge(
        &self,
        credential_epoch: Uuid,
        source: IpAddr,
        now: i64,
        provisioning: &totp::ManagerTotpProvisioning,
    ) -> Result<ManagerTotpSetup, ManagerTotpVerificationError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        challenges.recovery.clear();
        if challenges.recovery.len() >= RECOVERY_TOTP_CHALLENGE_CAPACITY {
            return Err(ManagerTotpVerificationError::Busy);
        }
        let challenge_id = unique_challenge_id(&challenges.recovery);
        challenges.recovery.insert(
            challenge_id,
            RecoveryTotpChallenge {
                credential_epoch,
                source,
                expires_at: now + SETUP_TOTP_CHALLENGE_TTL_SEC,
                attempts: 0,
                manual_secret: SensitiveSecret::new(
                    provisioning.manual_secret().to_unprotected_string(),
                ),
            },
        );
        Ok(ManagerTotpSetup {
            challenge: challenge_id,
            manual_secret: SensitiveSecret::new(
                provisioning.manual_secret().to_unprotected_string(),
            ),
            otpauth_uri: SensitiveSecret::new(provisioning.otpauth_uri().to_unprotected_string()),
            expires_in: SETUP_TOTP_CHALLENGE_TTL_SEC as u64,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn verify_recovery_totp_challenge(
        &self,
        challenge_id: Uuid,
        credential_epoch: Uuid,
        source: IpAddr,
        code: &str,
        minimum_step: i64,
        now: i64,
    ) -> Result<(SensitiveSecret, i64), ManagerTotpVerificationError> {
        let mut challenges = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_challenges(&mut challenges, now);
        let challenge = challenges
            .recovery
            .get_mut(&challenge_id)
            .ok_or(ManagerTotpVerificationError::ChallengeInvalidOrExpired)?;
        if challenge.credential_epoch != credential_epoch || challenge.source != source {
            return Err(ManagerTotpVerificationError::ChallengeInvalidOrExpired);
        }

        let result = self.verify_new_totp(
            &challenge.manual_secret,
            source,
            code,
            Some(minimum_step),
            now,
        );
        match result {
            Ok(matched_step) => {
                let manual_secret =
                    SensitiveSecret::new(challenge.manual_secret.to_unprotected_string());
                challenges.recovery.remove(&challenge_id);
                Ok((manual_secret, matched_step))
            }
            Err(error) if counts_challenge_attempt(error) => {
                challenge.attempts = challenge.attempts.saturating_add(1);
                let exhausted = challenge.attempts >= TOTP_CHALLENGE_ATTEMPT_LIMIT;
                if exhausted {
                    challenges.recovery.remove(&challenge_id);
                    Err(ManagerTotpVerificationError::ChallengeAttemptsExhausted)
                } else {
                    Err(error)
                }
            }
            Err(error) => Err(error),
        }
    }

    pub(super) async fn verify_active_totp(
        &self,
        ready: &ReadyManagerCredential,
        source: IpAddr,
        code: &str,
        now: i64,
    ) -> Result<i64, ManagerTotpVerificationError> {
        let active = match ready.totp() {
            ManagerTotpState::Enabled(active) => active,
            ManagerTotpState::Disabled => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerTotpState::Unavailable { .. } => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        };
        self.precheck_totp_source(source, now)?;
        if validate_manager_totp_code(code).is_err() {
            self.record_totp_failure(source, now);
            self.log_totp_rejected("invalid_format", None);
            return Err(ManagerTotpVerificationError::Invalid);
        }
        self.reserve_totp_global_verification(now)?;
        let secret = self
            .secret_encryption
            .decrypt_current(
                SecretDomain::ManagerTotp(MANAGER_ID),
                active.encrypted_secret(),
            )
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        let matched_step = match match_manager_totp_step(&secret, code, now) {
            Ok(Some(matched_step)) => matched_step,
            Ok(None) | Err(ManagerTotpPrimitiveError::InvalidCodeFormat) => {
                self.record_totp_failure(source, now);
                self.log_totp_rejected("invalid", None);
                return Err(ManagerTotpVerificationError::Invalid);
            }
            Err(_) => return Err(ManagerTotpVerificationError::Unavailable),
        };

        match ManagerCredential::advance_totp_step_if_newer(
            &self.database,
            &ready.credential_epoch().to_string(),
            matched_step,
            now,
        )
        .await
        {
            Ok(credential) => {
                self.install_totp_step_snapshot_if_current(
                    credential,
                    ready.credential_epoch(),
                    matched_step,
                )?;
                self.clear_totp_failures(source);
                Ok(matched_step)
            }
            Err(ManagerCredentialRepositoryError::TotpStepConflict) => {
                let error = self
                    .classify_totp_step_conflict(ready.credential_epoch(), matched_step, now)
                    .await;
                self.record_totp_failure(source, now);
                self.log_totp_rejected(
                    match error {
                        ManagerTotpVerificationError::StepReplayed { .. } => "replay",
                        ManagerTotpVerificationError::StepStale { .. } => "stale",
                        _ => "state_conflict",
                    },
                    None,
                );
                Err(error)
            }
            Err(error) => Err(map_totp_repository_error(error)),
        }
    }

    fn verify_new_totp(
        &self,
        secret: &SensitiveSecret,
        source: IpAddr,
        code: &str,
        minimum_step: Option<i64>,
        now: i64,
    ) -> Result<i64, ManagerTotpVerificationError> {
        self.precheck_totp_source(source, now)?;
        if validate_manager_totp_code(code).is_err() {
            self.record_totp_failure(source, now);
            self.log_totp_rejected("invalid_format", None);
            return Err(ManagerTotpVerificationError::Invalid);
        }
        self.reserve_totp_global_verification(now)?;
        let matched_step = match match_manager_totp_step(secret, code, now) {
            Ok(Some(matched_step)) => matched_step,
            Ok(None) | Err(ManagerTotpPrimitiveError::InvalidCodeFormat) => {
                self.record_totp_failure(source, now);
                self.log_totp_rejected("invalid", None);
                return Err(ManagerTotpVerificationError::Invalid);
            }
            Err(_) => return Err(ManagerTotpVerificationError::Unavailable),
        };
        if let Some(minimum_step) = minimum_step
            && matched_step <= minimum_step
        {
            self.record_totp_failure(source, now);
            let retry_after = totp_retry_after(now);
            let error = if matched_step == minimum_step {
                ManagerTotpVerificationError::StepReplayed { retry_after }
            } else {
                ManagerTotpVerificationError::StepStale { retry_after }
            };
            self.log_totp_rejected(
                if matched_step == minimum_step {
                    "replay"
                } else {
                    "stale"
                },
                None,
            );
            return Err(error);
        }
        self.clear_totp_failures(source);
        Ok(matched_step)
    }

    async fn classify_totp_step_conflict(
        &self,
        expected_epoch: Uuid,
        matched_step: i64,
        now: i64,
    ) -> ManagerTotpVerificationError {
        let current = ManagerCredential::load(&self.database).await.ok().flatten();
        let Some(current) = current else {
            return ManagerTotpVerificationError::Storage;
        };
        if current.credential_epoch != expected_epoch.to_string() {
            return ManagerTotpVerificationError::StateConflict;
        }
        let Some(last_accepted_step) = current.totp_last_accepted_step else {
            return ManagerTotpVerificationError::StateConflict;
        };
        let retry_after = totp_retry_after(now);
        if matched_step == last_accepted_step {
            ManagerTotpVerificationError::StepReplayed { retry_after }
        } else if matched_step < last_accepted_step {
            ManagerTotpVerificationError::StepStale { retry_after }
        } else {
            ManagerTotpVerificationError::StateConflict
        }
    }

    pub(super) async fn verify_current_password(
        &self,
        ready: &ReadyManagerCredential,
        source: IpAddr,
        submitted_password: &str,
    ) -> Result<(), ManagerTotpVerificationError> {
        let now = self.now();
        if let Some(retry_after) = self.source_retry_after(source, now) {
            return Err(ManagerTotpVerificationError::SourceRateLimited { retry_after });
        }
        let password = normalize_password(submitted_password)
            .map_err(|_| ManagerTotpVerificationError::CurrentPasswordInvalid)?;
        self.reserve_global_verification(now)
            .map_err(map_login_error_to_totp_error)?;
        match self
            .password_engine
            .verify(password, ready.password_verifier())
            .await
        {
            Ok(()) => {
                self.clear_login_failures(source);
                Ok(())
            }
            Err(PasswordOperationError::IncorrectPassword) => {
                self.record_login_failure(source, now);
                Err(ManagerTotpVerificationError::CurrentPasswordInvalid)
            }
            Err(PasswordOperationError::Busy) => {
                self.release_global_verification(now);
                Err(ManagerTotpVerificationError::Busy)
            }
            Err(PasswordOperationError::InvalidVerifier | PasswordOperationError::Runtime) => {
                self.mark_unavailable(CredentialUnavailableReason::InvalidVerifier);
                Err(ManagerTotpVerificationError::Unavailable)
            }
        }
    }

    pub(super) async fn verify_recovery_password(
        &self,
        ready: &ReadyManagerCredential,
        source: IpAddr,
        submitted_password: &str,
    ) -> Result<(), ManagerTotpVerificationError> {
        self.verify_current_password(ready, source, submitted_password)
            .await
            .map_err(|error| match error {
                ManagerTotpVerificationError::CurrentPasswordInvalid => {
                    ManagerTotpVerificationError::RecoveryCredentialsInvalid
                }
                other => other,
            })
    }

    async fn hash_recovery_codes(
        &self,
        now: i64,
    ) -> Result<
        (Vec<NewManagerTotpRecoveryCode>, ManagerTotpRecoveryCodes),
        ManagerTotpVerificationError,
    > {
        let generated = generate_manager_totp_recovery_codes();
        let mut verifier_rows = Vec::with_capacity(generated.len());
        let mut display_codes = Vec::with_capacity(generated.len());
        for code in generated {
            let verifier = self
                .password_engine
                .hash(code.normalized_for_hash())
                .await
                .map_err(|error| match error {
                    PasswordOperationError::Busy => ManagerTotpVerificationError::Busy,
                    _ => ManagerTotpVerificationError::Storage,
                })?;
            verifier_rows.push(NewManagerTotpRecoveryCode {
                code_id: code.code_id().to_string(),
                code_verifier: verifier.to_string(),
                created_at: now,
            });
            display_codes.push(SensitiveSecret::new(code.display().to_unprotected_string()));
        }
        Ok((verifier_rows, ManagerTotpRecoveryCodes(display_codes)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn complete_totp_install(
        &self,
        ready: &ReadyManagerCredential,
        expected_state: ExpectedManagerTotpState,
        manual_secret: SensitiveSecret,
        matched_step: i64,
        now: i64,
        evidence: ManagerReauthEvidence,
        revoke_reason: &str,
        event: &'static str,
    ) -> Result<ManagerTotpLifecycleResult, ManagerTotpVerificationError> {
        let encrypted = self
            .secret_encryption
            .encrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &manual_secret)
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        let (recovery_verifiers, recovery_codes) = self.hash_recovery_codes(now).await?;
        let new_epoch = Uuid::new_v4();
        let refresh_jti = generate_token_jti();
        let absolute_expires_at = now + REFRESH_TOKEN_ISSUE_SEC;
        let idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(absolute_expires_at);
        let mutation = ManagerCredential::install_totp_with_session(
            &self.database,
            &ready.credential_epoch().to_string(),
            expected_state,
            &new_epoch.to_string(),
            ManagerTotpSecret {
                secret_ciphertext: encrypted.ciphertext().to_vec(),
                secret_nonce: encrypted.nonce().to_vec(),
                secret_format_version: encrypted.format_version(),
                secret_key_fingerprint: encrypted.key_fingerprint().as_str().to_string(),
                last_accepted_step: matched_step,
                enabled_at: now,
            },
            recovery_verifiers,
            new_session(
                &refresh_jti,
                &new_epoch,
                now,
                idle_expires_at,
                absolute_expires_at,
            ),
            now,
            revoke_reason,
        )
        .await;
        let mutation = match mutation {
            Ok(mutation) => mutation,
            Err(ManagerCredentialRepositoryError::StateConflict)
                if expected_state == ExpectedManagerTotpState::Enabled =>
            {
                return Err(self
                    .classify_totp_step_conflict(ready.credential_epoch(), matched_step, now)
                    .await);
            }
            Err(other) => return Err(map_totp_repository_error(other)),
        };
        let installed = self
            .install_ready_snapshot(mutation.credential)
            .map_err(|_| ManagerTotpVerificationError::Unavailable)?;
        if !matches!(installed.totp(), ManagerTotpState::Enabled(_)) {
            return Err(ManagerTotpVerificationError::Unavailable);
        }
        let mut tokens = issue_token_pair(
            &mutation.session,
            &refresh_jti,
            installed.credential_epoch(),
            now,
            absolute_expires_at,
        );
        tokens.reauth = Some(ManagerSecretGovernanceReauth::new(evidence, now));
        self.replace_sessions_with(&mutation.session, &tokens);
        self.clear_all_totp_challenges();
        self.log_totp_lifecycle(event, mutation.session.id, mutation.revoked_sessions);
        Ok(ManagerTotpLifecycleResult {
            tokens,
            state: ManagerTotpPublicState::Enabled { enabled_at: now },
            recovery_codes: Some(recovery_codes),
            revoked_sessions: mutation.revoked_sessions,
        })
    }

    pub(super) fn precheck_totp_source(
        &self,
        source: IpAddr,
        now: i64,
    ) -> Result<(), ManagerTotpVerificationError> {
        let mut state = self
            .totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_protection(&mut state, now);
        if let Some(retry_after) = state
            .sources
            .get(&source)
            .and_then(|source_state| source_state.locked_until)
            .filter(|locked_until| *locked_until > now)
            .map(|locked_until| (locked_until - now).max(1) as u64)
        {
            return Err(ManagerTotpVerificationError::SourceRateLimited { retry_after });
        }
        Ok(())
    }

    pub(super) fn reserve_totp_global_verification(
        &self,
        now: i64,
    ) -> Result<(), ManagerTotpVerificationError> {
        let mut state = self
            .totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_protection(&mut state, now);
        if state.global_verifications.len() >= GLOBAL_TOTP_VERIFICATION_LIMIT {
            let retry_after = state
                .global_verifications
                .front()
                .map(|first| (first + GLOBAL_TOTP_VERIFICATION_WINDOW_SEC - now).max(1) as u64)
                .unwrap_or(1);
            return Err(ManagerTotpVerificationError::GlobalRateLimited { retry_after });
        }
        state.global_verifications.push_back(now);
        Ok(())
    }

    pub(super) fn release_totp_global_verification(&self, reserved_at: i64) {
        let mut state = self
            .totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.global_verifications.back() == Some(&reserved_at) {
            state.global_verifications.pop_back();
        }
    }

    pub(super) fn record_totp_failure(&self, source: IpAddr, now: i64) {
        let mut state = self
            .totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_totp_protection(&mut state, now);
        if !state.sources.contains_key(&source) && state.sources.len() >= TOTP_SOURCE_CAPACITY {
            return;
        }
        let source_state = state.sources.entry(source).or_default();
        source_state.failures.push_back(now);
        if source_state.failures.len() >= TOTP_FAILURE_LIMIT {
            source_state.locked_until = Some(now + TOTP_FAILURE_LOCK_SEC);
        }
    }

    pub(super) fn clear_totp_failures(&self, source: IpAddr) {
        self.totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sources
            .remove(&source);
    }

    fn prune_totp_protection(state: &mut TotpProtectionState, now: i64) {
        let failure_cutoff = now - TOTP_FAILURE_WINDOW_SEC;
        for source_state in state.sources.values_mut() {
            while source_state
                .failures
                .front()
                .is_some_and(|failed_at| *failed_at <= failure_cutoff)
            {
                source_state.failures.pop_front();
            }
            if source_state
                .locked_until
                .is_some_and(|locked_until| locked_until <= now)
            {
                source_state.locked_until = None;
            }
        }
        state.sources.retain(|_, source_state| {
            !source_state.failures.is_empty() || source_state.locked_until.is_some()
        });
        let global_cutoff = now - GLOBAL_TOTP_VERIFICATION_WINDOW_SEC;
        while state
            .global_verifications
            .front()
            .is_some_and(|attempted_at| *attempted_at <= global_cutoff)
        {
            state.global_verifications.pop_front();
        }
    }

    pub(super) fn prune_totp_challenges(state: &mut TotpChallengeState, now: i64) {
        state
            .login
            .retain(|_, challenge| challenge.expires_at > now);
        state
            .setup
            .retain(|_, challenge| challenge.expires_at > now);
        state
            .recovery
            .retain(|_, challenge| challenge.expires_at > now);
    }

    pub(super) fn clear_all_totp_challenges(&self) {
        let mut state = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.login.clear();
        state.setup.clear();
        state.recovery.clear();
    }

    pub(super) fn log_totp_rejected(&self, reason: &str, login_instance_id: Option<i64>) {
        let mut fields = vec![("reason", Some(reason.to_string()))];
        if let Some(login_instance_id) = login_instance_id {
            fields.push(("login_instance_id", Some(login_instance_id.to_string())));
        }
        warn!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.totp_verification_rejected",
                &fields,
            )
        );
    }

    pub(super) fn log_totp_lifecycle(
        &self,
        event: &'static str,
        login_instance_id: i64,
        revoked: usize,
    ) {
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                event,
                &[
                    ("login_instance_id", Some(login_instance_id.to_string())),
                    ("revoked_sessions", Some(revoked.to_string())),
                ],
            )
        );
    }

    pub(super) fn registry_from_instances(
        instances: Vec<ManagerAuthInstance>,
    ) -> SessionRegistryState {
        let mut sessions = HashMap::with_capacity(instances.len());
        for instance in instances {
            if instance.manager_id != MANAGER_ID
                || instance.manager_subject != MANAGER_SUBJECT
                || instance.session_version < 1
                || instance.refresh_generation < 1
                || instance.signing_key_id != manager_jwt_key_id()
                || Uuid::parse_str(&instance.credential_epoch).is_err()
            {
                warn!(
                    "{}",
                    crate::logging::event_message_with_fields(
                        "manager.auth.session_registry_unavailable",
                        &[("reason", Some("invalid_session_identity".to_string()))],
                    )
                );
                return SessionRegistryState::Unavailable;
            }
            let Some(session) = ActiveManagerSession::from_persisted(&instance) else {
                return SessionRegistryState::Unavailable;
            };
            sessions.insert(instance.id, session);
        }
        SessionRegistryState::Ready(sessions)
    }

    pub(super) fn ensure_session_registry_ready(&self) -> Result<(), SessionValidationError> {
        let registry = self
            .session_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*registry {
            SessionRegistryState::Ready(_) => Ok(()),
            SessionRegistryState::Unavailable => Err(SessionValidationError::Unavailable),
        }
    }

    pub(super) fn validate_session(
        &self,
        login_instance_id: i64,
        manager_id: i64,
        manager_subject: &str,
        session_version: i64,
        access_jti: &str,
    ) -> Result<(), SessionValidationError> {
        let now = self.now();
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let SessionRegistryState::Ready(sessions) = &mut *registry else {
            return Err(SessionValidationError::Unavailable);
        };
        let Some(session) = sessions.get(&login_instance_id) else {
            return Err(SessionValidationError::Invalid);
        };
        if session.expires_at <= now {
            sessions.remove(&login_instance_id);
            return Err(SessionValidationError::Invalid);
        }
        if session.manager_id != manager_id
            || session.manager_subject != manager_subject
            || session.session_version != session_version
            || session
                .access
                .as_ref()
                .is_none_or(|access| access.access_jti != access_jti)
        {
            return Err(SessionValidationError::Invalid);
        }
        Ok(())
    }

    pub(super) fn insert_session(&self, instance: &ManagerAuthInstance, pair: &AuthTokenPair) {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let SessionRegistryState::Ready(sessions) = &mut *registry {
            if let Some(session) = ActiveManagerSession::from_token_pair(instance, pair) {
                sessions.insert(instance.id, session);
            } else {
                *registry = SessionRegistryState::Unavailable;
            }
        }
    }

    pub(super) fn replace_sessions_with(
        &self,
        instance: &ManagerAuthInstance,
        pair: &AuthTokenPair,
    ) {
        let mut sessions = HashMap::with_capacity(1);
        let Some(session) = ActiveManagerSession::from_token_pair(instance, pair) else {
            *self
                .session_registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) =
                SessionRegistryState::Unavailable;
            return;
        };
        sessions.insert(instance.id, session);
        *self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            SessionRegistryState::Ready(sessions);
        self.access_flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|login_instance_id, _| *login_instance_id == instance.id);
    }

    pub(super) fn remove_session(&self, login_instance_id: i64) {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let SessionRegistryState::Ready(sessions) = &mut *registry {
            sessions.remove(&login_instance_id);
        }
        self.access_flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&login_instance_id);
    }

    pub(super) fn clear_sessions(&self) {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let SessionRegistryState::Ready(sessions) = &mut *registry {
            sessions.clear();
        }
        self.access_flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    pub(super) fn access_flight(&self, login_instance_id: i64) -> Arc<AsyncMutex<()>> {
        self.access_flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(login_instance_id)
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    pub(super) fn session_snapshot(
        &self,
        login_instance_id: i64,
        credential_epoch: Uuid,
        now: i64,
    ) -> Result<ActiveManagerSession, AccessTokenError> {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let SessionRegistryState::Ready(sessions) = &mut *registry else {
            return Err(AccessTokenError::Unavailable);
        };
        let Some(session) = sessions.get(&login_instance_id) else {
            return Err(AccessTokenError::Invalid);
        };
        if session.expires_at <= now {
            sessions.remove(&login_instance_id);
            return Err(AccessTokenError::Invalid);
        }
        if session.credential_epoch != credential_epoch {
            return Err(AccessTokenError::Invalid);
        }
        Ok(session.clone())
    }

    pub(super) fn install_secret_governance_reauth(
        &self,
        auth_context: &ManagerAuthContext,
        grant: ManagerSecretGovernanceReauth,
    ) -> Result<(), ManagerTotpVerificationError> {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let SessionRegistryState::Ready(sessions) = &mut *registry else {
            return Err(ManagerTotpVerificationError::Unavailable);
        };
        let Some(session) = sessions.get_mut(&auth_context.login_instance_id) else {
            return Err(ManagerTotpVerificationError::StateConflict);
        };
        if session.expires_at <= grant.verified_at
            || session.manager_id != auth_context.manager_id
            || session.manager_subject != auth_context.manager_subject
            || Some(session.session_version) != auth_context.historical_session_version
            || session.credential_epoch != auth_context.credential_epoch
        {
            return Err(ManagerTotpVerificationError::StateConflict);
        }
        session.secret_governance_reauth = Some(grant);
        Ok(())
    }

    pub(super) fn secret_governance_reauth_for_context(
        &self,
        auth_context: &ManagerAuthContext,
        now: i64,
    ) -> Result<ManagerSecretGovernanceReauth, ManagerTotpVerificationError> {
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let SessionRegistryState::Ready(sessions) = &mut *registry else {
            return Err(ManagerTotpVerificationError::Unavailable);
        };
        let Some(session) = sessions.get_mut(&auth_context.login_instance_id) else {
            return Err(ManagerTotpVerificationError::StateConflict);
        };
        if session.expires_at <= now
            || session.manager_id != auth_context.manager_id
            || session.manager_subject != auth_context.manager_subject
            || Some(session.session_version) != auth_context.historical_session_version
            || session.credential_epoch != auth_context.credential_epoch
        {
            return Err(ManagerTotpVerificationError::StateConflict);
        }
        let Some(grant) = session
            .secret_governance_reauth
            .filter(|reauth| reauth.verified_until > now)
        else {
            session.secret_governance_reauth = None;
            return Err(ManagerTotpVerificationError::ReauthRequired);
        };
        session.secret_governance_reauth = Some(grant);
        Ok(grant)
    }

    pub(super) async fn revoke_refresh_replay(
        &self,
        login_instance_id: i64,
        reason: &str,
        detected_at: i64,
    ) -> Result<AuthTokenPair, RefreshError> {
        match ManagerAuthInstance::revoke_instance(
            &self.database,
            login_instance_id,
            detected_at,
            "refresh_replay",
        )
        .await
        {
            Ok(_) => {
                self.remove_session(login_instance_id);
                self.log_refresh_replay(login_instance_id, reason, detected_at);
                Err(RefreshError::Replay)
            }
            Err(_) => {
                self.remove_session(login_instance_id);
                self.log_refresh_rejected("replay_revocation_storage", Some(login_instance_id));
                Err(RefreshError::Storage)
            }
        }
    }

    #[cfg(test)]
    pub(super) fn session_count(&self) -> Result<usize, SessionValidationError> {
        let registry = self
            .session_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*registry {
            SessionRegistryState::Ready(sessions) => Ok(sessions.len()),
            SessionRegistryState::Unavailable => Err(SessionValidationError::Unavailable),
        }
    }

    #[cfg(test)]
    pub(super) fn login_protection_counts(&self) -> (usize, usize) {
        let state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.sources.len(), state.global_verifications.len())
    }

    #[cfg(test)]
    pub(super) fn totp_protection_counts(&self) -> (usize, usize) {
        let state = self
            .totp_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.sources.len(), state.global_verifications.len())
    }

    #[cfg(test)]
    pub(super) fn totp_challenge_counts(&self) -> (usize, usize, usize) {
        let state = self
            .totp_challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.login.len(), state.setup.len(), state.recovery.len())
    }

    #[cfg(test)]
    pub(crate) fn secret_encryption(&self) -> &Arc<SecretEncryptionService> {
        &self.secret_encryption
    }

    #[cfg(test)]
    pub(super) fn pause_before_publication_for_test(&self) -> ManagerAuthPublicationTestGate {
        let gate = ManagerAuthPublicationTestGate {
            reached: Arc::new(Notify::new()),
            resume: Arc::new(Notify::new()),
            completed: Arc::new(Notify::new()),
        };
        *self
            .before_publication_gate
            .lock()
            .expect("manager auth publication test gate should lock") = Some(gate.clone());
        gate
    }

    #[cfg(test)]
    pub(super) async fn wait_before_publication_for_test(
        &self,
    ) -> Option<ManagerAuthPublicationTestGate> {
        let gate = self
            .before_publication_gate
            .lock()
            .expect("manager auth publication test gate should lock")
            .take();
        if let Some(gate) = &gate {
            gate.reached.notify_one();
            gate.resume.notified().await;
        }
        gate
    }

    pub(super) fn validate_refresh_epoch(&self, epoch: Uuid) -> Result<(), RefreshError> {
        match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready) if ready.credential_epoch() == epoch => Ok(()),
            ManagerCredentialSnapshot::Ready(_) | ManagerCredentialSnapshot::Uninitialized => {
                Err(RefreshError::EpochMismatch)
            }
            ManagerCredentialSnapshot::Unavailable(_) => Err(RefreshError::Unavailable),
        }
    }

    pub(super) fn install_ready_snapshot(
        &self,
        credential: ManagerCredential,
    ) -> Result<ReadyManagerCredential, BootstrapError> {
        let snapshot =
            ManagerCredentialSnapshot::from_credential(credential, &self.secret_encryption);
        let ManagerCredentialSnapshot::Ready(ready) = &snapshot else {
            self.replace_snapshot(snapshot);
            return Err(BootstrapError::Unavailable);
        };
        let ready = ready.clone();
        self.replace_snapshot(snapshot);
        Ok(ready)
    }

    pub(super) fn install_totp_step_snapshot_if_current(
        &self,
        credential: ManagerCredential,
        expected_epoch: Uuid,
        matched_step: i64,
    ) -> Result<(), ManagerTotpVerificationError> {
        if Uuid::parse_str(&credential.credential_epoch).ok() != Some(expected_epoch)
            || credential.totp_last_accepted_step != Some(matched_step)
        {
            return Err(ManagerTotpVerificationError::StateConflict);
        }

        let snapshot =
            ManagerCredentialSnapshot::from_credential(credential, &self.secret_encryption);
        let mut current = self
            .credential_snapshot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match &*current {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() != expected_epoch =>
            {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Ready(ready) => match ready.totp() {
                ManagerTotpState::Enabled(totp) if totp.last_accepted_step() >= matched_step => {
                    return Ok(());
                }
                ManagerTotpState::Enabled(_) => {}
                ManagerTotpState::Disabled => {
                    return Err(ManagerTotpVerificationError::StateConflict);
                }
                ManagerTotpState::Unavailable { .. } => {
                    return Err(ManagerTotpVerificationError::Unavailable);
                }
            },
            ManagerCredentialSnapshot::Uninitialized => {
                return Err(ManagerTotpVerificationError::StateConflict);
            }
            ManagerCredentialSnapshot::Unavailable(_) => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        }

        match &snapshot {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() == expected_epoch
                    && matches!(
                        ready.totp(),
                        ManagerTotpState::Enabled(totp)
                            if totp.last_accepted_step() == matched_step
                    ) =>
            {
                *current = snapshot;
                Ok(())
            }
            _ => {
                *current = snapshot;
                Err(ManagerTotpVerificationError::Unavailable)
            }
        }
    }

    pub(super) fn mark_unavailable(&self, reason: CredentialUnavailableReason) {
        self.replace_snapshot(ManagerCredentialSnapshot::Unavailable(reason));
        warn!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.credential_snapshot_unavailable",
                &[("reason", Some(snapshot_reason_code(reason).to_string()))],
            )
        );
    }

    pub(super) fn snapshot(&self) -> ManagerCredentialSnapshot {
        self.credential_snapshot
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn replace_snapshot(&self, snapshot: ManagerCredentialSnapshot) {
        *self
            .credential_snapshot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = snapshot;
    }

    pub(super) fn now(&self) -> i64 {
        (self.now)()
    }

    pub(super) fn source_retry_after(&self, source: IpAddr, now: i64) -> Option<u64> {
        let mut state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_login_protection(&mut state, now);
        state
            .sources
            .get(&source)
            .and_then(|source_state| source_state.locked_until)
            .filter(|locked_until| *locked_until > now)
            .map(|locked_until| (locked_until - now).max(1) as u64)
    }

    pub(super) fn record_login_failure(&self, source: IpAddr, now: i64) {
        let mut state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_login_protection(&mut state, now);
        if !state.sources.contains_key(&source) && state.sources.len() >= LOGIN_SOURCE_CAPACITY {
            return;
        }
        let source_state = state.sources.entry(source).or_default();
        source_state.failures.push_back(now);
        if source_state.failures.len() >= LOGIN_FAILURE_LIMIT as usize {
            source_state.locked_until = Some(now + LOGIN_FAILURE_LOCK_SEC);
        }
    }

    pub(super) fn clear_login_failures(&self, source: IpAddr) {
        let mut state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.sources.remove(&source);
    }

    pub(super) fn reserve_global_verification(&self, now: i64) -> Result<(), LoginError> {
        let mut state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_login_protection(&mut state, now);
        if state.global_verifications.len() >= GLOBAL_LOGIN_VERIFICATION_LIMIT {
            let retry_after = state
                .global_verifications
                .front()
                .map(|first| (first + GLOBAL_LOGIN_VERIFICATION_WINDOW_SEC - now).max(1) as u64)
                .unwrap_or(1);
            self.log_login_rejected("global_rate_limited");
            return Err(LoginError::GlobalRateLimited { retry_after });
        }
        state.global_verifications.push_back(now);
        Ok(())
    }

    pub(super) fn release_global_verification(&self, reserved_at: i64) {
        let mut state = self
            .login_protection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.global_verifications.back() == Some(&reserved_at) {
            state.global_verifications.pop_back();
        }
    }

    fn prune_login_protection(state: &mut LoginProtectionState, now: i64) {
        let failure_cutoff = now - LOGIN_FAILURE_WINDOW_SEC;
        for source_state in state.sources.values_mut() {
            while source_state
                .failures
                .front()
                .is_some_and(|failed_at| *failed_at <= failure_cutoff)
            {
                source_state.failures.pop_front();
            }
            if source_state
                .locked_until
                .is_some_and(|locked_until| locked_until <= now)
            {
                source_state.locked_until = None;
            }
        }
        state.sources.retain(|_, source_state| {
            !source_state.failures.is_empty() || source_state.locked_until.is_some()
        });

        let global_cutoff = now - GLOBAL_LOGIN_VERIFICATION_WINDOW_SEC;
        while state
            .global_verifications
            .front()
            .is_some_and(|attempted_at| *attempted_at <= global_cutoff)
        {
            state.global_verifications.pop_front();
        }
    }

    pub(super) fn log_bootstrap_rejected(&self, reason: &str) {
        warn!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.bootstrap_rejected",
                &[("reason", Some(reason.to_string()))],
            )
        );
    }

    pub(super) fn log_login_rejected(&self, reason: &str) {
        warn!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.login_failed",
                &[("reason", Some(reason.to_string()))],
            )
        );
    }

    pub(super) fn log_refresh_rejected(&self, reason: &str, login_instance_id: Option<i64>) {
        let mut fields = vec![("reason", Some(reason.to_string()))];
        if let Some(login_instance_id) = login_instance_id {
            fields.push(("login_instance_id", Some(login_instance_id.to_string())));
        }
        warn!(
            "{}",
            crate::logging::event_message_with_fields("manager.auth.refresh_rejected", &fields)
        );
    }

    fn log_refresh_replay(&self, login_instance_id: i64, reason: &str, detected_at: i64) {
        warn!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.refresh_replay_detected",
                &[
                    ("login_instance_id", Some(login_instance_id.to_string())),
                    ("reason", Some(reason.to_string())),
                    ("detected_at", Some(detected_at.to_string())),
                ],
            )
        );
    }
}
