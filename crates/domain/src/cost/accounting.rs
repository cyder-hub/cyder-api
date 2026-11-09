//! One policy for wallet participation and cost attribution.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    bincode::Encode,
    bincode::Decode,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AccountingMode {
    ValuationOnly,
    WalletOnly,
    #[default]
    CostOnly,
    WalletAndCost,
}

impl AccountingMode {
    pub const ALL: [Self; 4] = [
        Self::ValuationOnly,
        Self::WalletOnly,
        Self::CostOnly,
        Self::WalletAndCost,
    ];

    pub const fn requires_wallet(self) -> bool {
        matches!(self, Self::WalletOnly | Self::WalletAndCost)
    }

    pub const fn includes_cost(self) -> bool {
        matches!(self, Self::CostOnly | Self::WalletAndCost)
    }

    /// UI switches are a projection, never a second stored policy.
    pub const fn from_switches(wallet: bool, cost: bool) -> Self {
        match (wallet, cost) {
            (false, false) => Self::ValuationOnly,
            (true, false) => Self::WalletOnly,
            (false, true) => Self::CostOnly,
            (true, true) => Self::WalletAndCost,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ValuationOnly => "VALUATION_ONLY",
            Self::WalletOnly => "WALLET_ONLY",
            Self::CostOnly => "COST_ONLY",
            Self::WalletAndCost => "WALLET_AND_COST",
        }
    }
}

impl fmt::Display for AccountingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("unknown accounting mode")]
pub struct InvalidAccountingMode;

impl FromStr for AccountingMode {
    type Err = InvalidAccountingMode;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == value)
            .ok_or(InvalidAccountingMode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_modes_round_trip_switches_and_strict_wire_values() {
        for mode in AccountingMode::ALL {
            assert_eq!(
                AccountingMode::from_switches(mode.requires_wallet(), mode.includes_cost()),
                mode
            );
            assert_eq!(mode.as_str().parse::<AccountingMode>().unwrap(), mode);
            let encoded = serde_json::to_string(&mode).unwrap();
            assert_eq!(
                serde_json::from_str::<AccountingMode>(&encoded).unwrap(),
                mode
            );
            assert_eq!(encoded, format!("\"{}\"", mode.as_str()));
        }
        assert_eq!(AccountingMode::default(), AccountingMode::CostOnly);
        for value in [
            "FREE",
            "METERED",
            "UNCLASSIFIED",
            "wallet_only",
            "",
            " COST_ONLY",
        ] {
            assert!(value.parse::<AccountingMode>().is_err());
            assert!(serde_json::from_value::<AccountingMode>(serde_json::json!(value)).is_err());
        }
    }
}
