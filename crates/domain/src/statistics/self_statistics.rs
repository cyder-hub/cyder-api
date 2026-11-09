//! Whole-request personal statistics, independent of the operator's component
//! scopes. Adapters supply frozen evidence and verified ledger inputs, never
//! current model mappings, estimated prices, or a guessed User owner.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    RequestTotals, StatisticsArithmeticError, StatisticsPreset, StatisticsRange,
    StatisticsTimeError, StatisticsTimezone, TokenTotals,
};
use crate::{
    credit::{AccountCurrency, CreditSettlementStatus},
    enums::{RequestOperation, RequestRecordStatus},
    usage::observation::{
        RequestUsageFact, UsageAccountingRole, UsageCache, UsageDirection, UsageMeasure,
        UsageModality, UsageObservationScope, UsagePurpose, UsageQuantityKey, UsageQuantityValue,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelfStatisticsPreset {
    Today,
    Yesterday,
    LastSevenDays,
    LastThirtyDays,
    ThisMonth,
    LastMonth,
}

impl SelfStatisticsPreset {
    pub const ALL: [Self; 6] = [
        Self::Today,
        Self::Yesterday,
        Self::LastSevenDays,
        Self::LastThirtyDays,
        Self::ThisMonth,
        Self::LastMonth,
    ];

    pub fn resolve(
        self,
        timezone: StatisticsTimezone,
        as_of_ms: i64,
    ) -> Result<StatisticsRange, StatisticsTimeError> {
        let preset = match self {
            Self::Today => StatisticsPreset::Today,
            Self::Yesterday => StatisticsPreset::Yesterday,
            Self::LastSevenDays => StatisticsPreset::LastSevenDays,
            Self::LastThirtyDays => StatisticsPreset::LastThirtyDays,
            Self::ThisMonth => StatisticsPreset::ThisMonth,
            Self::LastMonth => StatisticsPreset::LastMonth,
        };
        let range = StatisticsRange::preset_bounds(preset, timezone, as_of_ms)?;
        if range.start_ms == range.end_ms && range.start_ms >= 0 {
            return Ok(range);
        }
        range.validate(as_of_ms)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelfStatisticsGrouping {
    #[default]
    Physical,
    Logical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SelfStatisticsModelOrder {
    #[default]
    Requests,
    TotalTokens,
    WalletDebit,
}

/// Filtering is independent of the selected display grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum SelfStatisticsModelFilter {
    Physical { id: i64 },
    Logical { id: i64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfStatisticsFilters {
    pub model: Option<SelfStatisticsModelFilter>,
    pub api_key_id: Option<i64>,
    pub operation: Option<RequestOperation>,
}

impl SelfStatisticsFilters {
    pub fn validate(self) -> Result<Self, SelfStatisticsError> {
        let model_id = self.model.map(|model| match model {
            SelfStatisticsModelFilter::Physical { id }
            | SelfStatisticsModelFilter::Logical { id } => id,
        });
        if model_id.is_some_and(|id| id <= 0) || self.api_key_id.is_some_and(|id| id <= 0) {
            return Err(SelfStatisticsError::InvalidIdentity);
        }
        Ok(self)
    }

    pub fn matches(self, request: &SelfStatisticsDimensions) -> bool {
        let model_matches = match self.model {
            None => true,
            Some(SelfStatisticsModelFilter::Physical { id }) => {
                request.primary.as_ref().is_some_and(|model| model.id == id)
            }
            Some(SelfStatisticsModelFilter::Logical { id }) => {
                request.logical.as_ref().is_some_and(|model| model.id == id)
            }
        };
        model_matches
            && self.api_key_id.is_none_or(|id| id == request.api_key_id)
            && self
                .operation
                .is_none_or(|value| value == request.operation)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfStatisticsFrozenModel {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfStatisticsDimensions {
    pub request_record_id: i64,
    pub received_at: i64,
    pub user_id: i64,
    pub api_key_id: i64,
    pub primary: Option<SelfStatisticsFrozenModel>,
    pub logical: Option<SelfStatisticsFrozenModel>,
    pub operation: RequestOperation,
}

impl SelfStatisticsDimensions {
    pub fn validate(&self) -> Result<(), SelfStatisticsError> {
        // A positive persisted User ID is sufficient, including retained rows
        // without username_snapshot. Never resolve ownership from today's Key.
        if self.user_id <= 0 {
            return Err(SelfStatisticsError::UntrustedOwner);
        }
        if self.request_record_id <= 0 || self.api_key_id <= 0 || self.received_at < 0 {
            return Err(SelfStatisticsError::InvalidIdentity);
        }
        for model in self.primary.iter().chain(&self.logical) {
            if model.id <= 0 || model.name.is_empty() || model.name.len() > 256 {
                return Err(SelfStatisticsError::InvalidIdentity);
            }
        }
        Ok(())
    }

    pub fn group(&self, grouping: SelfStatisticsGrouping) -> SelfStatisticsGroup {
        match grouping {
            SelfStatisticsGrouping::Physical => self
                .primary
                .as_ref()
                .map_or(SelfStatisticsGroup::Unknown, |model| {
                    SelfStatisticsGroup::Physical(model.id)
                }),
            SelfStatisticsGrouping::Logical => {
                if let Some(model) = &self.logical {
                    SelfStatisticsGroup::Logical(model.id)
                } else if self.primary.is_some() {
                    SelfStatisticsGroup::PhysicalDirect
                } else {
                    SelfStatisticsGroup::Unknown
                }
            }
        }
    }

    pub fn label(&self, grouping: SelfStatisticsGrouping) -> Option<SelfStatisticsLabel> {
        let model = match grouping {
            SelfStatisticsGrouping::Physical => self.primary.as_ref(),
            SelfStatisticsGrouping::Logical => self.logical.as_ref(),
        }?;
        Some(SelfStatisticsLabel {
            received_at: self.received_at,
            request_record_id: self.request_record_id,
            name: model.name.clone(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SelfStatisticsGroup {
    Physical(i64),
    Logical(i64),
    PhysicalDirect,
    Unknown,
}

/// The ordering is evidence time followed by stable request ID, not ingest time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfStatisticsLabel {
    pub received_at: i64,
    pub request_record_id: i64,
    pub name: String,
}

impl SelfStatisticsLabel {
    pub fn merge_latest(&mut self, other: &Self) {
        if (other.received_at, other.request_record_id) > (self.received_at, self.request_record_id)
        {
            *self = other.clone();
        }
    }
}

/// Includes the retained SQL vocabulary; all containers and detail observations
/// are excluded before summing. Current Usage Chargeable maps to Chargeable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfStatisticsUsageRole {
    Chargeable,
    BillableLeaf,
    BillableContainer,
    ReconciliationTotal,
    Detail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfStatisticsUsageQuantity {
    pub component_ordinal: u16,
    pub key: UsageQuantityKey,
    pub role: SelfStatisticsUsageRole,
    pub value: UsageQuantityValue,
}

pub fn self_token_totals(
    quantities: impl IntoIterator<Item = SelfStatisticsUsageQuantity>,
) -> Result<TokenTotals, SelfStatisticsError> {
    let mut seen = BTreeSet::new();
    let mut components = BTreeMap::<u16, [Option<Option<u64>>; 4]>::new();
    for quantity in quantities {
        let key = quantity.key;
        if !matches!(
            quantity.role,
            SelfStatisticsUsageRole::Chargeable | SelfStatisticsUsageRole::BillableLeaf
        ) || key.measure != UsageMeasure::Token
            || key.modality != UsageModality::Text
            || key.purpose != UsagePurpose::Standard
            || key.scope != UsageObservationScope::Component
        {
            continue;
        }
        let index = match (key.direction, key.cache) {
            (UsageDirection::Input, UsageCache::Uncached) => 0,
            (UsageDirection::Input, UsageCache::Write) => 1,
            (UsageDirection::Input, UsageCache::Read) => 2,
            (UsageDirection::Output, UsageCache::NotApplicable) => 3,
            _ => continue,
        };
        if !seen.insert((quantity.component_ordinal, index)) {
            return Err(SelfStatisticsError::DuplicateTokenLeaf);
        }
        let value = match quantity.value {
            UsageQuantityValue::Known { quantity, .. } => {
                if quantity > i64::MAX as u64 {
                    return Err(SelfStatisticsError::Arithmetic(
                        StatisticsArithmeticError::Overflow,
                    ));
                }
                Some(quantity)
            }
            UsageQuantityValue::Unknown { .. } => None,
            UsageQuantityValue::NotApplicable => continue,
        };
        components.entry(quantity.component_ordinal).or_default()[index] = Some(value);
    }
    let mut totals = TokenTotals::default();
    for values in components.values() {
        for (index, sample) in values.iter().enumerate() {
            if let Some(value) = sample {
                match index {
                    0 => totals.uncached_input.add(*value),
                    1 => totals.cache_write_input.add(*value),
                    2 => totals.cache_read_input.add(*value),
                    _ => totals.output.add(*value),
                }?;
            }
        }
        // Missing and not-applicable leaves create no fake unknown/zero sample.
        // Only a complete known three-way partition contributes a cache ratio.
        if let [Some(Some(uncached)), Some(Some(write)), Some(Some(read)), _] = *values {
            totals
                .cache_ratio
                .add_component(Some(uncached), Some(write), Some(read))?;
        }
    }
    Ok(totals)
}

pub fn self_usage_fact_totals(fact: &RequestUsageFact) -> Result<TokenTotals, SelfStatisticsError> {
    self_token_totals(fact.components().iter().flat_map(|component| {
        component
            .quantities()
            .iter()
            .map(|quantity| SelfStatisticsUsageQuantity {
                component_ordinal: component.identity().component_id,
                key: quantity.key,
                role: match quantity.accounting_role {
                    UsageAccountingRole::Chargeable => SelfStatisticsUsageRole::Chargeable,
                    UsageAccountingRole::ReconciliationTotal => {
                        SelfStatisticsUsageRole::ReconciliationTotal
                    }
                    UsageAccountingRole::Detail => SelfStatisticsUsageRole::Detail,
                },
                value: quantity.value,
            })
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfStatisticsVerifiedDebit {
    amount_picos: i64,
    currency: AccountCurrency,
    partial: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelfStatisticsWalletObservation {
    Debit(SelfStatisticsVerifiedDebit),
    /// A terminal absence of a verifiable debit. Never an estimated charge.
    Unknown,
    /// Settlement/source work has not completed at the read snapshot.
    Pending,
}

impl SelfStatisticsWalletObservation {
    pub fn from_posted_request(
        status: crate::request_evidence::facts::WalletSettlementStatus,
        currency: AccountCurrency,
        amount_picos: i64,
        ledger_delta_picos: Option<i64>,
    ) -> Result<Self, SelfStatisticsError> {
        use crate::request_evidence::facts::WalletSettlementStatus::*;
        if amount_picos < 0
            || ledger_delta_picos
                != if amount_picos > 0 {
                    amount_picos.checked_neg()
                } else {
                    None
                }
            || status == NotRequired && amount_picos != 0
            || status == Unsettled && amount_picos != 0
        {
            return Err(SelfStatisticsError::DebitMismatch);
        }
        Ok(Self::Debit(SelfStatisticsVerifiedDebit {
            amount_picos,
            currency,
            partial: matches!(status, PartiallySettled | Unsettled),
        }))
    }

    pub fn from_settlement(
        status: CreditSettlementStatus,
        currency: AccountCurrency,
        converted_amount_picos: Option<i64>,
        ledger_delta_picos: Option<i64>,
        component_allocations: &[Option<i64>],
    ) -> Result<Self, SelfStatisticsError> {
        if status == CreditSettlementStatus::Unsettled {
            if converted_amount_picos.is_some()
                || ledger_delta_picos.is_some()
                || component_allocations.iter().any(Option::is_some)
            {
                return Err(SelfStatisticsError::DebitMismatch);
            }
            return Ok(Self::Unknown);
        }
        let Some(amount) = converted_amount_picos.filter(|amount| *amount >= 0) else {
            return Err(SelfStatisticsError::DebitMismatch);
        };
        let actual = match ledger_delta_picos {
            Some(delta) if delta < 0 => delta
                .checked_neg()
                .ok_or(SelfStatisticsError::DebitMismatch)?,
            None if amount == 0 && status == CreditSettlementStatus::Settled => 0,
            None if amount == 0 && status == CreditSettlementStatus::PartiallySettled => {
                if component_allocations
                    .iter()
                    .flatten()
                    .any(|value| *value != 0)
                {
                    return Err(SelfStatisticsError::DebitMismatch);
                }
                return Ok(Self::Unknown);
            }
            None => return Ok(Self::Pending),
            Some(_) => return Err(SelfStatisticsError::DebitMismatch),
        };
        let mut allocation = 0_i64;
        for value in component_allocations.iter().flatten() {
            if *value < 0 {
                return Err(SelfStatisticsError::DebitMismatch);
            }
            allocation = allocation
                .checked_add(*value)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        if amount != actual || allocation != actual {
            return Err(SelfStatisticsError::DebitMismatch);
        }
        Ok(Self::Debit(SelfStatisticsVerifiedDebit {
            amount_picos: actual,
            currency,
            partial: status == CreditSettlementStatus::PartiallySettled,
        }))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelfStatisticsWalletTotals {
    pub currency: Option<AccountCurrency>,
    pub known_debit_picos: i128,
    pub known_requests: u64,
    pub unknown_requests: u64,
    pub pending_requests: u64,
    /// Subset of known_requests, whose known debit is a lower bound.
    pub partial_requests: u64,
}

impl SelfStatisticsWalletTotals {
    pub fn observe(value: SelfStatisticsWalletObservation) -> Self {
        match value {
            SelfStatisticsWalletObservation::Debit(debit) => Self {
                currency: Some(debit.currency),
                known_debit_picos: i128::from(debit.amount_picos),
                known_requests: 1,
                partial_requests: u64::from(debit.partial),
                ..Self::default()
            },
            SelfStatisticsWalletObservation::Unknown => Self {
                unknown_requests: 1,
                ..Self::default()
            },
            SelfStatisticsWalletObservation::Pending => Self {
                pending_requests: 1,
                ..Self::default()
            },
        }
    }

    pub fn merge(&mut self, other: Self) -> Result<(), SelfStatisticsError> {
        if self.currency.is_some() && other.currency.is_some() && self.currency != other.currency {
            return Err(SelfStatisticsError::MixedCurrency);
        }
        let mut next = *self;
        next.currency = self.currency.or(other.currency);
        next.known_debit_picos = next
            .known_debit_picos
            .checked_add(other.known_debit_picos)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        for (target, value) in [
            (&mut next.known_requests, other.known_requests),
            (&mut next.unknown_requests, other.unknown_requests),
            (&mut next.pending_requests, other.pending_requests),
            (&mut next.partial_requests, other.partial_requests),
        ] {
            *target = target
                .checked_add(value)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        *self = next;
        Ok(())
    }

    pub const fn complete_debit_picos(self) -> Option<i128> {
        if self.unknown_requests == 0 && self.pending_requests == 0 && self.partial_requests == 0 {
            Some(self.known_debit_picos)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelfStatisticsTotals {
    pub requests: RequestTotals,
    pub tokens: TokenTotals,
    pub wallet: SelfStatisticsWalletTotals,
}

impl SelfStatisticsTotals {
    pub fn merge(&mut self, other: Self) -> Result<(), SelfStatisticsError> {
        let mut next = *self;
        next.requests.merge(other.requests)?;
        next.tokens.merge(other.tokens)?;
        next.wallet.merge(other.wallet)?;
        *self = next;
        Ok(())
    }
}

pub fn self_request_totals(
    dimensions: &SelfStatisticsDimensions,
    status: RequestRecordStatus,
    duration_ms: i64,
    ttft_ms: Option<i64>,
    tokens: TokenTotals,
    wallet: SelfStatisticsWalletObservation,
) -> Result<SelfStatisticsTotals, SelfStatisticsError> {
    dimensions.validate()?;
    let mut requests = RequestTotals::default();
    requests.add(status, duration_ms, ttft_ms)?;
    Ok(SelfStatisticsTotals {
        requests,
        tokens,
        wallet: SelfStatisticsWalletTotals::observe(wallet),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SelfStatisticsError {
    #[error("personal statistics require a trusted persisted User owner")]
    UntrustedOwner,
    #[error("invalid personal statistics identity")]
    InvalidIdentity,
    #[error("duplicate effective text token leaf")]
    DuplicateTokenLeaf,
    #[error("wallet settlement, debit and component allocations differ")]
    DebitMismatch,
    #[error("personal statistics cannot sum different wallet currencies")]
    MixedCurrency,
    #[error(transparent)]
    Arithmetic(#[from] StatisticsArithmeticError),
}

#[cfg(test)]
mod tests;
