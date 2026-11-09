use super::*;
use crate::cost::rate_card::CurrencyCode;
use std::collections::BTreeMap;

/// Overlapping source gaps. Union these per request before counting requests;
/// never add stage counts to infer a distinct affected-request total.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationsMoneyGaps {
    pub unpriced: bool,
    pub unknown_usage: bool,
    pub missing_fx: bool,
    pub pending_settlement: bool,
    pub uncertain_settlement: bool,
    pub pending_projection: bool,
    pub unclassified_policy: bool,
}
impl OperationsMoneyGaps {
    pub const fn any(self) -> bool {
        self.unpriced
            || self.unknown_usage
            || self.missing_fx
            || self.pending_settlement
            || self.uncertain_settlement
            || self.pending_projection
            || self.unclassified_policy
    }
    pub fn union(&mut self, other: Self) {
        self.unpriced |= other.unpriced;
        self.unknown_usage |= other.unknown_usage;
        self.missing_fx |= other.missing_fx;
        self.pending_settlement |= other.pending_settlement;
        self.uncertain_settlement |= other.uncertain_settlement;
        self.pending_projection |= other.pending_projection;
        self.unclassified_policy |= other.unclassified_policy;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperationsGapCounts {
    pub unpriced: u64,
    pub unknown_usage: u64,
    pub missing_fx: u64,
    pub pending_settlement: u64,
    pub uncertain_settlement: u64,
    pub pending_projection: u64,
    pub unclassified_policy: u64,
}
impl OperationsGapCounts {
    pub fn observe(g: OperationsMoneyGaps) -> Self {
        Self {
            unpriced: u64::from(g.unpriced),
            unknown_usage: u64::from(g.unknown_usage),
            missing_fx: u64::from(g.missing_fx),
            pending_settlement: u64::from(g.pending_settlement),
            uncertain_settlement: u64::from(g.uncertain_settlement),
            pending_projection: u64::from(g.pending_projection),
            unclassified_policy: u64::from(g.unclassified_policy),
        }
    }
    pub fn merge(&mut self, other: Self) -> Result<(), OperationsError> {
        let mut next = *self;
        for (target, amount) in [
            (&mut next.unpriced, other.unpriced),
            (&mut next.unknown_usage, other.unknown_usage),
            (&mut next.missing_fx, other.missing_fx),
            (&mut next.pending_settlement, other.pending_settlement),
            (&mut next.uncertain_settlement, other.uncertain_settlement),
            (&mut next.pending_projection, other.pending_projection),
            (&mut next.unclassified_policy, other.unclassified_policy),
        ] {
            *target = target
                .checked_add(amount)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        *self = next;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationsMoneyExclusion {
    Policy,
    ZeroUsage,
    NotApplicable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OperationsMoneyAmount {
    /// A saved owner USD share has no independent original-currency subtotal.
    RecordedUsd {
        picos: Option<i64>,
        status: crate::request_evidence::facts::PricingStatus,
    },
    Known {
        currency: CurrencyCode,
        picos: i64,
        usd_picos: Option<i64>,
    },
    Unknown,
    Excluded(OperationsMoneyExclusion),
}

/// An adapter supplies stored amounts and verified FX facts, never an estimate
/// or an on-the-fly re-rating. Partial known subtotals can coexist with gaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationsMoneyObservation {
    pub amount: OperationsMoneyAmount,
    pub gaps: OperationsMoneyGaps,
}
impl OperationsMoneyObservation {
    pub fn validate(&self) -> Result<(), OperationsError> {
        match &self.amount {
            OperationsMoneyAmount::RecordedUsd { picos, status } => {
                use crate::request_evidence::facts::PricingStatus::*;
                let valid = match status {
                    Rated | PartiallyRated => picos.is_some_and(|p| p >= 0),
                    NotBillable => *picos == Some(0),
                    Unrated | RatingFailed => picos.is_none(),
                };
                if !valid || self.gaps.missing_fx || self.gaps.pending_projection {
                    return Err(OperationsError::InvalidMoney);
                }
            }
            OperationsMoneyAmount::Unknown if !self.gaps.any() => {
                return Err(OperationsError::InvalidMoney);
            }
            OperationsMoneyAmount::Known {
                currency,
                picos,
                usd_picos,
            } => {
                if *picos < 0
                    || usd_picos.is_some_and(|v| v < 0)
                    || self.gaps.missing_fx != usd_picos.is_none()
                    || (currency.as_str() == "USD" && *usd_picos != Some(*picos))
                {
                    return Err(OperationsError::InvalidMoney);
                }
            }
            OperationsMoneyAmount::Excluded(_) if self.gaps.any() => {
                return Err(OperationsError::InvalidMoney);
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsMoneyTotals {
    pub source_picos: BTreeMap<CurrencyCode, i128>,
    pub known_usd_picos: i128,
    pub known_source_components: u64,
    pub known_usd_components: u64,
    pub unknown_amount_components: u64,
    pub excluded_components: u64,
    pub affected_requests: u64,
    pub affected_components: u64,
    pub request_gaps: OperationsGapCounts,
    pub component_gaps: OperationsGapCounts,
}

impl OperationsMoneyTotals {
    /// Prepare one request from immutable observations, including verified
    /// wallet allocations. This does not authorize a debit or perform FX.
    pub fn from_observations<'a>(
        observations: impl IntoIterator<Item = &'a OperationsMoneyObservation>,
    ) -> Result<Self, OperationsError> {
        Self::components(observations)
    }

    /// Missing request-level evidence has no invented component. Only a
    /// single-request contribution may add these overlapping coverage flags.
    pub fn with_request_gaps(mut self, gaps: OperationsMoneyGaps) -> Result<Self, OperationsError> {
        let counts = self.request_gaps;
        let existing = counts.unpriced > 0
            || counts.unknown_usage > 0
            || counts.missing_fx > 0
            || counts.pending_settlement > 0
            || counts.uncertain_settlement > 0
            || counts.pending_projection > 0
            || counts.unclassified_policy > 0;
        if self.affected_requests > 1
            || existing && self.affected_requests != 1
            || [
                counts.unpriced,
                counts.unknown_usage,
                counts.missing_fx,
                counts.pending_settlement,
                counts.uncertain_settlement,
                counts.pending_projection,
                counts.unclassified_policy,
            ]
            .into_iter()
            .any(|n| n > 1)
        {
            return Err(OperationsError::InvalidMoney);
        }
        let mut union = OperationsMoneyGaps {
            unpriced: counts.unpriced == 1,
            unknown_usage: counts.unknown_usage == 1,
            missing_fx: counts.missing_fx == 1,
            pending_settlement: counts.pending_settlement == 1,
            uncertain_settlement: counts.uncertain_settlement == 1,
            pending_projection: counts.pending_projection == 1,
            unclassified_policy: counts.unclassified_policy == 1,
        };
        union.union(gaps);
        self.request_gaps = OperationsGapCounts::observe(union);
        self.affected_requests = u64::from(self.affected_requests != 0 || union.any());
        Ok(self)
    }

    pub(super) fn components<'a>(
        observations: impl IntoIterator<Item = &'a OperationsMoneyObservation>,
    ) -> Result<Self, OperationsError> {
        let mut total = Self::default();
        let mut gaps = OperationsMoneyGaps::default();
        let mut incomplete = false;
        for (index, observation) in observations.into_iter().enumerate() {
            if index >= crate::usage::observation::MAX_USAGE_COMPONENTS {
                return Err(OperationsError::InvalidComponents);
            }
            observation.validate()?;
            gaps.union(observation.gaps);
            total
                .component_gaps
                .merge(OperationsGapCounts::observe(observation.gaps))?;
            let unknown = matches!(
                observation.amount,
                OperationsMoneyAmount::Unknown
                    | OperationsMoneyAmount::RecordedUsd {
                        status: crate::request_evidence::facts::PricingStatus::PartiallyRated
                            | crate::request_evidence::facts::PricingStatus::Unrated
                            | crate::request_evidence::facts::PricingStatus::RatingFailed,
                        ..
                    }
            );
            incomplete |= unknown;
            total.affected_components += u64::from(observation.gaps.any() || unknown);
            match &observation.amount {
                OperationsMoneyAmount::RecordedUsd { picos, .. } => {
                    if let Some(picos) = picos {
                        total.known_usd_picos = total
                            .known_usd_picos
                            .checked_add(i128::from(*picos))
                            .ok_or(StatisticsArithmeticError::Overflow)?;
                        total.known_usd_components += 1;
                    } else {
                        total.unknown_amount_components += 1;
                    }
                }
                OperationsMoneyAmount::Known {
                    currency,
                    picos,
                    usd_picos,
                } => {
                    let value = total.source_picos.entry(currency.clone()).or_default();
                    *value = value
                        .checked_add(i128::from(*picos))
                        .ok_or(StatisticsArithmeticError::Overflow)?;
                    if let Some(usd) = usd_picos {
                        total.known_usd_picos = total
                            .known_usd_picos
                            .checked_add(i128::from(*usd))
                            .ok_or(StatisticsArithmeticError::Overflow)?;
                        total.known_usd_components += 1;
                    }
                    total.known_source_components += 1;
                }
                OperationsMoneyAmount::Unknown => total.unknown_amount_components += 1,
                OperationsMoneyAmount::Excluded(_) => total.excluded_components += 1,
            }
        }
        total.affected_requests = u64::from(gaps.any() || incomplete);
        total.request_gaps = OperationsGapCounts::observe(gaps);
        Ok(total)
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), OperationsError> {
        if self.known_usd_picos < 0
            || other.known_usd_picos < 0
            || self
                .source_picos
                .values()
                .chain(other.source_picos.values())
                .any(|v| *v < 0)
        {
            return Err(OperationsError::InvalidMoney);
        }
        let mut next = self.clone();
        for (currency, amount) in &other.source_picos {
            let target = next.source_picos.entry(currency.clone()).or_default();
            *target = target
                .checked_add(*amount)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        next.known_usd_picos = next
            .known_usd_picos
            .checked_add(other.known_usd_picos)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        for (target, amount) in [
            (
                &mut next.known_source_components,
                other.known_source_components,
            ),
            (&mut next.known_usd_components, other.known_usd_components),
            (
                &mut next.unknown_amount_components,
                other.unknown_amount_components,
            ),
            (&mut next.excluded_components, other.excluded_components),
            (&mut next.affected_requests, other.affected_requests),
            (&mut next.affected_components, other.affected_components),
        ] {
            *target = target
                .checked_add(amount)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        next.request_gaps.merge(other.request_gaps)?;
        next.component_gaps.merge(other.component_gaps)?;
        *self = next;
        Ok(())
    }
    pub fn complete_usd_picos(&self) -> Option<i128> {
        (self.affected_requests == 0 && self.unknown_amount_components == 0)
            .then_some(self.known_usd_picos)
    }
    pub fn known_usd_subtotal_picos(&self) -> Option<i128> {
        (self.known_usd_components > 0).then_some(self.known_usd_picos)
    }
}
