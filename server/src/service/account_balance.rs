use std::sync::Arc;

use chrono::Utc;
use cyder_database::{api_key::ApiKeyRepository, runtime::DatabaseRuntime};
use cyder_domain::{
    api_key::{ApiKeyAuthenticationState, classify_api_key_authentication_snapshot, hash_api_key},
    credit::{AccountCurrency, format_picos_decimal},
};

use crate::service::app_state::AppState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AccountBalanceView {
    pub(crate) balance: String,
    pub(crate) currency: AccountCurrency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountBalanceError {
    InvalidApiKey,
    ApiKeyDisabled,
    ApiKeyExpired,
    AccountUnavailable,
    ServiceUnavailable,
}

pub(crate) struct AccountBalanceService {
    database: Arc<DatabaseRuntime>,
}

impl AccountBalanceService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self { database }
    }

    pub(crate) async fn query(
        &self,
        app_state: &AppState,
        api_key_secret: &str,
    ) -> Result<AccountBalanceView, AccountBalanceError> {
        if app_state.portable_config_runtime().restart_required() {
            return Err(AccountBalanceError::ServiceUnavailable);
        }
        let _request_guard = app_state
            .proxy_lifecycle()
            .register_proxy_request()
            .map_err(|_| AccountBalanceError::ServiceUnavailable)?;
        if app_state.portable_config_runtime().restart_required() {
            return Err(AccountBalanceError::ServiceUnavailable);
        }
        if !api_key_secret.starts_with("cyder-") {
            return Err(AccountBalanceError::InvalidApiKey);
        }

        let api_key_hash = hash_api_key(api_key_secret);
        let snapshot =
            ApiKeyRepository::get_account_balance_snapshot_by_hash(&self.database, &api_key_hash)
                .await
                .map_err(|_| AccountBalanceError::ServiceUnavailable)?
                .ok_or(AccountBalanceError::InvalidApiKey)?;

        if app_state.portable_config_runtime().restart_required() {
            return Err(AccountBalanceError::ServiceUnavailable);
        }

        match classify_api_key_authentication_snapshot(
            &snapshot.name,
            snapshot.is_enabled,
            snapshot.expires_at,
            snapshot.is_deleted,
            Utc::now().timestamp_millis(),
        ) {
            ApiKeyAuthenticationState::Active => {}
            ApiKeyAuthenticationState::Disabled { .. } => {
                return Err(AccountBalanceError::ApiKeyDisabled);
            }
            ApiKeyAuthenticationState::Expired { .. } => {
                return Err(AccountBalanceError::ApiKeyExpired);
            }
            ApiKeyAuthenticationState::InvalidOrDeleted => {
                return Err(AccountBalanceError::InvalidApiKey);
            }
        }

        let account = snapshot
            .account
            .ok_or(AccountBalanceError::AccountUnavailable)?;
        Ok(AccountBalanceView {
            balance: format_picos_decimal(account.available_amount_picos),
            currency: account.currency,
        })
    }
}

#[cfg(test)]
mod tests;
