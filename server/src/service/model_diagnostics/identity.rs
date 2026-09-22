use std::sync::Arc;

use async_trait::async_trait;
use cyder_database::{
    api_key::ApiKeyRepository,
    error::PersistenceError,
    model_diagnostics::{DiagnosticSettingsRepository, DiagnosticSettingsRepositoryError},
    runtime::DatabaseRuntime,
};
use cyder_domain::api_key::{ApiKey, ApiKeyAuthenticationState, classify_api_key_authentication};
use thiserror::Error;

#[derive(Clone, Debug)]
pub(crate) struct DiagnosticConsumerIdentity {
    pub(crate) api_key: ApiKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub(crate) enum DiagnosticConsumerIdentityUnavailable {
    #[error("the diagnostic consumer API key is not configured")]
    NotConfigured,
    #[error("the configured diagnostic consumer API key no longer exists")]
    Missing,
    #[error("the configured diagnostic consumer API key is disabled")]
    Disabled,
    #[error("the configured diagnostic consumer API key is expired")]
    Expired,
}

#[derive(Debug, Error)]
pub(crate) enum DiagnosticConsumerIdentityError {
    #[error(transparent)]
    Unavailable(#[from] DiagnosticConsumerIdentityUnavailable),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

#[async_trait]
pub(crate) trait DiagnosticConsumerIdentityResolver: Send + Sync {
    async fn resolve(
        &self,
        now_ms: i64,
    ) -> Result<DiagnosticConsumerIdentity, DiagnosticConsumerIdentityError>;
}

#[derive(Clone)]
pub(crate) struct ConfiguredApiKeyIdentityResolver {
    database: Arc<DatabaseRuntime>,
}

impl ConfiguredApiKeyIdentityResolver {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self { database }
    }
}

#[async_trait]
impl DiagnosticConsumerIdentityResolver for ConfiguredApiKeyIdentityResolver {
    async fn resolve(
        &self,
        now_ms: i64,
    ) -> Result<DiagnosticConsumerIdentity, DiagnosticConsumerIdentityError> {
        let settings = DiagnosticSettingsRepository::get(&self.database)
            .await
            .map_err(|error| match error {
                DiagnosticSettingsRepositoryError::Persistence(error) => {
                    DiagnosticConsumerIdentityError::Persistence(error)
                }
                DiagnosticSettingsRepositoryError::RevisionConflict { .. } => {
                    DiagnosticConsumerIdentityError::Persistence(
                        PersistenceError::InternalServerError(Some(
                            "diagnostic settings read returned a revision conflict".to_string(),
                        )),
                    )
                }
            })?;
        let api_key_id = settings
            .default_api_key_id
            .ok_or(DiagnosticConsumerIdentityUnavailable::NotConfigured)?;
        let api_key = match ApiKeyRepository::get_by_id(&self.database, api_key_id).await {
            Ok(api_key) => api_key,
            Err(PersistenceError::DatabaseFatal(Some(message)))
                if message.contains("Record not found") =>
            {
                return Err(DiagnosticConsumerIdentityUnavailable::Missing.into());
            }
            Err(error) => return Err(error.into()),
        };
        match classify_api_key_authentication(&api_key, now_ms) {
            ApiKeyAuthenticationState::Active => Ok(DiagnosticConsumerIdentity { api_key }),
            ApiKeyAuthenticationState::Disabled { .. } => {
                Err(DiagnosticConsumerIdentityUnavailable::Disabled.into())
            }
            ApiKeyAuthenticationState::Expired { .. } => {
                Err(DiagnosticConsumerIdentityUnavailable::Expired.into())
            }
            ApiKeyAuthenticationState::InvalidOrDeleted => {
                Err(DiagnosticConsumerIdentityUnavailable::Missing.into())
            }
        }
    }
}
