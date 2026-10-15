use super::*;

impl ManagerAuthService {
    pub async fn access_for_session(
        &self,
        login_instance_id: i64,
        credential_epoch: Uuid,
    ) -> Result<String, AccessTokenError> {
        self.ensure_session_registry_ready()
            .map_err(|_| AccessTokenError::Unavailable)?;
        let now = self.now();
        let before_flight = self.session_snapshot(login_instance_id, credential_epoch, now)?;
        if let Some(access) = &before_flight.access
            && access.expires_at - now > ACCESS_CACHE_REFRESH_THRESHOLD_SEC
        {
            return Ok(access.token.clone());
        }

        let flight = self.access_flight(login_instance_id);
        let _flight_guard = flight.lock().await;
        let now = self.now();
        let after_flight = self.session_snapshot(login_instance_id, credential_epoch, now)?;
        if let Some(access) = &after_flight.access
            && access.expires_at - now > ACCESS_CACHE_REFRESH_THRESHOLD_SEC
        {
            return Ok(access.token.clone());
        }
        let fallback = after_flight
            .access
            .clone()
            .filter(|access| access.expires_at > now);

        match self
            .rotate_refresh_token(&after_flight.current_refresh_token)
            .await
        {
            Ok(pair) => Ok(pair.access_token),
            Err(RefreshError::Storage | RefreshError::Unavailable) => fallback
                .map(|access| access.token)
                .ok_or(AccessTokenError::Storage),
            Err(RefreshError::Replay) => Err(AccessTokenError::Replay),
            Err(RefreshError::Invalid | RefreshError::EpochMismatch) => {
                Err(AccessTokenError::Invalid)
            }
        }
    }

    #[cfg(test)]
    pub async fn refresh(&self, refresh_token: &str) -> Result<AuthTokenPair, RefreshError> {
        let refresh = decode_refresh_token(refresh_token).map_err(|_| RefreshError::Invalid)?;
        let flight = self.access_flight(refresh.login_instance_id);
        let _flight_guard = flight.lock().await;
        self.rotate_refresh_token(refresh_token).await
    }

    async fn rotate_refresh_token(
        &self,
        refresh_token: &str,
    ) -> Result<AuthTokenPair, RefreshError> {
        self.ensure_session_registry_ready()
            .map_err(|_| RefreshError::Unavailable)?;
        let refresh = decode_refresh_token(refresh_token).map_err(|_| {
            self.log_refresh_rejected("invalid_token", None);
            RefreshError::Invalid
        })?;
        self.validate_refresh_epoch(refresh.credential_epoch)?;
        let current_session = self
            .session_snapshot(
                refresh.login_instance_id,
                refresh.credential_epoch,
                self.now(),
            )
            .map_err(|error| match error {
                AccessTokenError::Unavailable => RefreshError::Unavailable,
                AccessTokenError::Storage => RefreshError::Storage,
                AccessTokenError::Invalid | AccessTokenError::Replay => RefreshError::Invalid,
            })?;
        if current_session.current_refresh_token != refresh_token
            || current_session.current_refresh_jti != refresh.jwt_id
            || current_session.refresh_generation != refresh.refresh_generation
        {
            return self
                .revoke_refresh_replay(refresh.login_instance_id, "stale_token", self.now())
                .await;
        }

        let instance = ManagerAuthInstance::get_instance(&self.database, refresh.login_instance_id)
            .await
            .map_err(|_| RefreshError::Storage)?
            .ok_or_else(|| {
                self.log_refresh_rejected("instance_missing", Some(refresh.login_instance_id));
                RefreshError::Invalid
            })?;
        let now = self.now();
        if instance.manager_id != refresh.manager_id || instance.manager_subject != MANAGER_SUBJECT
        {
            self.log_refresh_rejected("instance_mismatch", Some(instance.id));
            return Err(RefreshError::Invalid);
        }
        if instance.revoked_at.is_some()
            || instance.idle_expires_at <= now
            || instance.absolute_expires_at <= now
        {
            self.remove_session(instance.id);
            self.log_refresh_rejected("instance_inactive", Some(instance.id));
            return Err(RefreshError::Invalid);
        }
        if instance.current_refresh_jti != refresh.jwt_id
            || instance.refresh_generation != refresh.refresh_generation
            || instance.credential_epoch != refresh.credential_epoch.to_string()
            || instance.signing_key_id != manager_jwt_key_id()
        {
            return self
                .revoke_refresh_replay(instance.id, "stale_token", now)
                .await;
        }

        let new_refresh_jti = generate_token_jti();
        let new_idle_expires_at = (now + REFRESH_FAMILY_IDLE_SEC).min(instance.absolute_expires_at);
        let rotated = ManagerAuthInstance::rotate_refresh_jti(
            &self.database,
            instance.id,
            &refresh.jwt_id,
            refresh.refresh_generation,
            &refresh.credential_epoch.to_string(),
            new_refresh_jti.clone(),
            now,
            new_idle_expires_at,
        )
        .await
        .map_err(|_| RefreshError::Storage)?;
        let rotated = match rotated {
            Some(rotated) => rotated,
            None => {
                let current = ManagerAuthInstance::get_instance(&self.database, instance.id)
                    .await
                    .map_err(|_| RefreshError::Storage)?;
                if current.is_some_and(|current| {
                    current.manager_id == refresh.manager_id
                        && current.manager_subject == MANAGER_SUBJECT
                        && current.revoked_at.is_none()
                        && current.idle_expires_at > now
                        && current.absolute_expires_at > now
                        && (current.current_refresh_jti != refresh.jwt_id
                            || current.refresh_generation != refresh.refresh_generation
                            || current.credential_epoch != refresh.credential_epoch.to_string())
                }) {
                    return self
                        .revoke_refresh_replay(instance.id, "rotation_conflict", now)
                        .await;
                }
                self.log_refresh_rejected("rotation_conflict", Some(instance.id));
                return Err(RefreshError::Invalid);
            }
        };
        self.validate_refresh_epoch(refresh.credential_epoch)?;
        debug!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.refresh_rotated",
                &[("login_instance_id", Some(rotated.id.to_string()))],
            )
        );

        let mut pair = issue_token_pair(
            &rotated,
            &new_refresh_jti,
            refresh.credential_epoch,
            now,
            rotated.absolute_expires_at,
        );
        pair.reauth = current_session
            .secret_governance_reauth
            .filter(|reauth| reauth.verified_until > now);
        self.insert_session(&rotated, &pair);
        Ok(pair)
    }

    pub async fn logout_session(
        &self,
        login_instance_id: i64,
        credential_epoch: Uuid,
    ) -> Result<(), LogoutError> {
        let now = self.now();
        let revoked = ManagerAuthInstance::revoke_instance_for_epoch(
            &self.database,
            login_instance_id,
            &credential_epoch.to_string(),
            now,
            "logout",
        )
        .await
        .map_err(|_| LogoutError::Storage)?;
        self.remove_session(login_instance_id);
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.logout",
                &[
                    ("login_instance_id", Some(login_instance_id.to_string())),
                    ("revoked", Some(revoked.is_some().to_string())),
                ],
            )
        );
        Ok(())
    }

    pub async fn logout_all(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
        totp_code: Option<&str>,
    ) -> Result<usize, ManagerTotpVerificationError> {
        let service = self.clone();
        let auth_context = auth_context.clone();
        let current_password = Zeroizing::new(current_password.to_string());
        let totp_code = totp_code.map(|code| Zeroizing::new(code.to_string()));
        await_cancellation_safe(async move {
            service
                .logout_all_owned(
                    &auth_context,
                    source,
                    current_password.as_str(),
                    totp_code.as_ref().map(|code| code.as_str()),
                )
                .await
        })
        .await
        .unwrap_or(Err(ManagerTotpVerificationError::Unavailable))
    }

    async fn logout_all_owned(
        &self,
        auth_context: &ManagerAuthContext,
        source: IpAddr,
        current_password: &str,
        totp_code: Option<&str>,
    ) -> Result<usize, ManagerTotpVerificationError> {
        let _lifecycle = self
            .credential_lifecycle
            .try_lock()
            .map_err(|_| ManagerTotpVerificationError::Busy)?;
        let ready = self.ready_for_lifecycle(auth_context)?;
        self.verify_current_password(&ready, source, current_password)
            .await?;
        match ready.totp() {
            ManagerTotpState::Disabled => {}
            ManagerTotpState::Enabled(_) => {
                let code = totp_code.ok_or(ManagerTotpVerificationError::Required)?;
                self.verify_active_totp(&ready, source, code, self.now())
                    .await?;
            }
            ManagerTotpState::Unavailable { .. } => {
                return Err(ManagerTotpVerificationError::Unavailable);
            }
        }
        let now = self.now();
        let revoked = ManagerAuthInstance::revoke_all_active(&self.database, now, "logout_all")
            .await
            .map_err(|_| ManagerTotpVerificationError::Storage)?;
        self.clear_sessions();
        info!(
            "{}",
            crate::logging::event_message_with_fields(
                "manager.auth.logout_all",
                &[("revoked_sessions", Some(revoked.to_string()))],
            )
        );
        Ok(revoked)
    }

    pub fn validate_access_context(
        &self,
        auth_context: &ManagerAuthContext,
    ) -> Result<(), AccessCredentialError> {
        match self.snapshot() {
            ManagerCredentialSnapshot::Ready(ready)
                if ready.credential_epoch() == auth_context.credential_epoch =>
            {
                self.validate_session(
                    auth_context.login_instance_id,
                    auth_context.manager_id,
                    &auth_context.manager_subject,
                    auth_context
                        .historical_session_version
                        .ok_or(AccessCredentialError::SessionInvalid)?,
                    &auth_context.access_jti,
                )
                .map_err(|error| match error {
                    SessionValidationError::Invalid => AccessCredentialError::SessionInvalid,
                    SessionValidationError::Unavailable => {
                        AccessCredentialError::SessionUnavailable
                    }
                })
            }
            ManagerCredentialSnapshot::Ready(_) | ManagerCredentialSnapshot::Uninitialized => {
                Err(AccessCredentialError::EpochMismatchOrUninitialized)
            }
            ManagerCredentialSnapshot::Unavailable(_) => Err(AccessCredentialError::Unavailable),
        }
    }

    pub async fn cleanup_expired_instances(&self) -> Result<usize, PersistenceError> {
        let now = self.now();
        let removed = ManagerAuthInstance::cleanup_expired_instances(&self.database, now).await?;
        let mut registry = self
            .session_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let SessionRegistryState::Ready(sessions) = &mut *registry {
            sessions.retain(|_, session| session.expires_at > now);
        }
        Ok(removed)
    }
}
