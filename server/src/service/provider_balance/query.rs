//! Shared bounded transport errors and request lifecycle support.
use super::{PROVIDER_BALANCE_BODY_LIMIT_BYTES, ProviderBalanceService};
use crate::{
    config::NonStreamResponseConfig,
    service::{
        app_state::AppState,
        lifecycle::{LifecycleSnapshot, ShutdownPhase},
        provider_credential::ProviderCredentialError,
        upstream_response::{UpstreamHttpErrorKind, UpstreamResponseReadError},
    },
};
use chrono::Utc;
pub(crate) use cyder_domain::provider::balance::AllowanceBatchResult as ProviderBalanceBatchResult;
use cyder_domain::provider::balance::{AllowanceError, AllowanceErrorCode};
use std::time::Duration;
use tokio::sync::watch;

pub(super) const OLLAMA_CLOUD_BALANCE_URL: &str = "https://ollama.com/api/balance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ProviderBalanceServiceError {
    #[error("Provider allowance target was not found")]
    ProviderNotFound,
    #[error("Provider allowance target preparation failed")]
    PreparationFailed,
    #[error("Provider allowance queries are unavailable while shutting down")]
    ShuttingDown,
}

impl ProviderBalanceService {
    pub(super) fn ensure_available(
        &self,
        state: &AppState,
    ) -> Result<(), ProviderBalanceServiceError> {
        if state.lifecycle_snapshot().phase != ShutdownPhase::Running {
            return Err(ProviderBalanceServiceError::ShuttingDown);
        }
        Ok(())
    }
}

pub(super) fn map_credential_error(error: ProviderCredentialError) -> AllowanceError {
    let code = match error {
        ProviderCredentialError::CredentialUnavailable
        | ProviderCredentialError::NoEnabledCredential => AllowanceErrorCode::CredentialUnavailable,
        ProviderCredentialError::ProxyRequiredButNotConfigured => {
            AllowanceErrorCode::ProxyNotConfigured
        }
        ProviderCredentialError::VertexTokenUnavailable
        | ProviderCredentialError::InvalidAuthHeader => AllowanceErrorCode::AuthFailed,
        ProviderCredentialError::DeadlineExceeded => AllowanceErrorCode::Timeout,
        ProviderCredentialError::RuntimeStateUnavailable
        | ProviderCredentialError::UnsupportedProtocol => AllowanceErrorCode::InternalError,
    };
    AllowanceError::new(code)
}

pub(super) fn map_send_error(error: reqwest::Error) -> AllowanceError {
    AllowanceError::new(match UpstreamHttpErrorKind::from_reqwest(&error) {
        UpstreamHttpErrorKind::Timeout => AllowanceErrorCode::Timeout,
        UpstreamHttpErrorKind::Connect => AllowanceErrorCode::ConnectError,
        _ => AllowanceErrorCode::InternalError,
    })
}

pub(super) fn map_body_error(error: UpstreamResponseReadError) -> AllowanceError {
    AllowanceError::new(match error {
        UpstreamResponseReadError::Timeout { .. } => AllowanceErrorCode::Timeout,
        UpstreamResponseReadError::InvalidContentEncoding
        | UpstreamResponseReadError::InvalidGzip => AllowanceErrorCode::UnsupportedEncoding,
        UpstreamResponseReadError::RawBodyLimitExceeded { .. }
        | UpstreamResponseReadError::DecodedBodyLimitExceeded { .. } => {
            AllowanceErrorCode::ResponseTooLarge
        }
        UpstreamResponseReadError::Transport { kind }
            if kind == UpstreamHttpErrorKind::Timeout.as_str() =>
        {
            AllowanceErrorCode::Timeout
        }
        UpstreamResponseReadError::Transport { kind }
            if kind == UpstreamHttpErrorKind::Connect.as_str() =>
        {
            AllowanceErrorCode::ConnectError
        }
        UpstreamResponseReadError::InvalidContentLength
        | UpstreamResponseReadError::Transport { .. } => AllowanceErrorCode::InternalError,
    })
}

pub(super) async fn wait_for_lifecycle_stop(lifecycle: &mut watch::Receiver<LifecycleSnapshot>) {
    loop {
        if lifecycle.borrow().phase != ShutdownPhase::Running {
            return;
        }
        if lifecycle.changed().await.is_err() {
            return;
        }
    }
}

pub(super) const fn balance_body_limits() -> NonStreamResponseConfig {
    NonStreamResponseConfig {
        raw_body_limit_bytes: PROVIDER_BALANCE_BODY_LIMIT_BYTES,
        decoded_body_limit_bytes: PROVIDER_BALANCE_BODY_LIMIT_BYTES,
    }
}

pub(super) fn unix_millis() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

pub(super) fn duration_millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}
