use cyder_domain::credit::AccountCurrency;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct WalletConfig {
    pub default_currency: AccountCurrency,
}

impl Default for WalletConfig {
    fn default() -> Self {
        Self {
            default_currency: AccountCurrency::Usd,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_wallet_default_is_usd_while_historical_migration_default_stays_cny() {
        assert_eq!(
            WalletConfig::default().default_currency,
            AccountCurrency::Usd
        );
        assert_eq!(
            cyder_domain::credit::DEFAULT_ACCOUNT_CURRENCY,
            AccountCurrency::Cny
        );
    }
}
