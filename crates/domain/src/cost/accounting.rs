//! One policy for wallet participation and cost attribution. Historical FREE
//! and METERED values are decoded separately and never accepted as new policy.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::enums::BillingMode;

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

    /// Applies only when appending a new configuration version at upgrade.
    /// Do not use this mapping to interpret retained request facts.
    pub const fn for_configuration_upgrade(previous: BillingMode) -> Self {
        match previous {
            BillingMode::Free => Self::CostOnly,
            BillingMode::Metered => Self::WalletAndCost,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAttribution {
    Included,
    Excluded,
    Unclassified,
}

/// Read-only interpretation of the frozen policy on a retained component or
/// profile version. It deliberately has no Serialize implementation: public
/// responses project explicit attribution and valuation coverage instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RetainedAccountingPolicy {
    LegacyFree,
    LegacyMetered,
    Current(AccountingMode),
}

impl RetainedAccountingPolicy {
    pub const fn from_legacy(mode: BillingMode) -> Self {
        match mode {
            BillingMode::Free => Self::LegacyFree,
            BillingMode::Metered => Self::LegacyMetered,
        }
    }

    /// The only boundary that accepts old physical billing_mode column values.
    pub fn from_storage(value: &str) -> Result<Self, InvalidAccountingMode> {
        match value {
            "FREE" => Ok(Self::LegacyFree),
            "METERED" => Ok(Self::LegacyMetered),
            _ => value.parse().map(Self::Current),
        }
    }

    pub const fn requires_wallet(self) -> bool {
        match self {
            Self::LegacyFree => false,
            Self::LegacyMetered => true,
            Self::Current(mode) => mode.requires_wallet(),
        }
    }

    pub const fn cost_attribution(self) -> CostAttribution {
        match self {
            Self::LegacyFree | Self::LegacyMetered => CostAttribution::Unclassified,
            Self::Current(mode) if mode.includes_cost() => CostAttribution::Included,
            Self::Current(_) => CostAttribution::Excluded,
        }
    }

    /// Old FREE stored zeros never prove a known valuation. Other policies
    /// still need their immutable cost facts to establish amount completeness.
    pub const fn legacy_valuation_is_unrated(self) -> bool {
        matches!(self, Self::LegacyFree)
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

    #[test]
    fn configuration_upgrade_does_not_reclassify_history() {
        for old in [BillingMode::Free, BillingMode::Metered] {
            let historical = RetainedAccountingPolicy::from_legacy(old);
            let new = AccountingMode::for_configuration_upgrade(old);
            assert!(new.includes_cost());
            assert_eq!(new.requires_wallet(), historical.requires_wallet());
            assert_eq!(historical.cost_attribution(), CostAttribution::Unclassified);
            assert_eq!(
                historical.legacy_valuation_is_unrated(),
                old == BillingMode::Free
            );
        }
        assert_eq!(
            RetainedAccountingPolicy::from_storage("FREE").unwrap(),
            RetainedAccountingPolicy::LegacyFree
        );
        assert_eq!(
            RetainedAccountingPolicy::from_storage("METERED").unwrap(),
            RetainedAccountingPolicy::LegacyMetered
        );
        for mode in AccountingMode::ALL {
            let policy = RetainedAccountingPolicy::from_storage(mode.as_str()).unwrap();
            assert_eq!(policy, RetainedAccountingPolicy::Current(mode));
            assert_eq!(
                policy.cost_attribution(),
                if mode.includes_cost() {
                    CostAttribution::Included
                } else {
                    CostAttribution::Excluded
                }
            );
            assert!(!policy.legacy_valuation_is_unrated());
        }
        assert!(RetainedAccountingPolicy::from_storage("UNKNOWN").is_err());
    }
}
