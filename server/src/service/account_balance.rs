use std::sync::Arc;

use chrono::Utc;
use cyder_database::{
    runtime::DatabaseRuntime,
    user::{UserKeyRepository, UserRepository},
};
use cyder_domain::{
    api_key::hash_api_key,
    credit::{AccountCurrency, format_picos_decimal},
    enums::CreditAccountStatus,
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
        let _request_guard = app_state
            .proxy_lifecycle()
            .register_proxy_request()
            .map_err(|_| AccountBalanceError::ServiceUnavailable)?;
        let api_key_hash = hash_api_key(api_key_secret);
        let key = UserKeyRepository::get_by_hash(&self.database, &api_key_hash)
            .await
            .map_err(|_| AccountBalanceError::ServiceUnavailable)?
            .ok_or(AccountBalanceError::InvalidApiKey)?;
        if !key.is_enabled || !key.user_enabled {
            return Err(AccountBalanceError::ApiKeyDisabled);
        }
        if key
            .expires_at
            .is_some_and(|expires_at| expires_at <= Utc::now().timestamp_millis())
        {
            return Err(AccountBalanceError::ApiKeyExpired);
        }
        let account = UserRepository::get(&self.database, key.user_id)
            .await
            .map_err(|_| AccountBalanceError::AccountUnavailable)?;
        if account.account_id != key.account_id
            || account.account_status != CreditAccountStatus::Open
        {
            return Err(AccountBalanceError::AccountUnavailable);
        }
        Ok(AccountBalanceView {
            balance: format_picos_decimal(account.available_amount_picos),
            currency: account.currency,
        })
    }
}

#[cfg(test)]
mod tests;
