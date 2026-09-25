//! Wallet admission and lenient valuation share the same frozen price graph.

use super::{DispatchPricingAdmissionError, FrozenCreditAdmissionV2, KnownDispatchPriceFactV3};
use crate::{
    cost::rating::{
        v4::MAX_COST_ISSUES_V4,
        v5::FrozenRateCardAny,
        v6::{FrozenComponentPricingV1, KnownDispatchPriceIssueV1, RatingContextV5},
    },
    enums::CreditAccountStatus,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenDispatchPricingV5 {
    pub rating: RatingContextV5,
    pub credit: Option<FrozenCreditAdmissionV2>,
    pub valid_until: Option<i64>,
    known_facts: Vec<KnownDispatchPriceFactV3>,
}

impl FrozenDispatchPricingV5 {
    pub fn try_new(
        rating: RatingContextV5,
        credit: Option<FrozenCreditAdmissionV2>,
        valid_until: Option<i64>,
        known_facts: &[KnownDispatchPriceFactV3],
    ) -> Result<Self, DispatchPricingAdmissionError> {
        if !rating.is_dispatch_ready() {
            return Err(DispatchPricingAdmissionError::ComponentNotReady);
        }
        if valid_until.is_some_and(|boundary| boundary <= rating.pricing_at()) {
            return Err(DispatchPricingAdmissionError::InvalidBoundary);
        }
        if rating.requires_wallet() {
            let credit = credit
                .as_ref()
                .ok_or(DispatchPricingAdmissionError::InvalidCredit)?;
            if credit.account_id <= 0
                || credit.api_key_id <= 0
                || credit.revision < 0
                || credit.verified_at < 0
                || credit.verified_at > rating.pricing_at()
                || Some(&credit.currency) != rating.account_currency()
            {
                return Err(DispatchPricingAdmissionError::InvalidCredit);
            }
            if credit.status != CreditAccountStatus::Open {
                return Err(DispatchPricingAdmissionError::CreditClosed);
            }
            if credit.available_amount_picos <= 0 {
                return Err(DispatchPricingAdmissionError::CreditExhausted);
            }
        } else if credit.is_some() {
            return Err(DispatchPricingAdmissionError::InvalidCredit);
        }
        let mut seen = BTreeSet::new();
        if known_facts.len() > MAX_COST_ISSUES_V4 {
            return Err(DispatchPricingAdmissionError::InvalidKnownFact);
        }
        for fact in known_facts {
            if !seen.insert((fact.component_id, fact.selector))
                || rating.component(fact.component_id).is_none()
            {
                return Err(DispatchPricingAdmissionError::InvalidKnownFact);
            }
        }
        let mut components = rating.components().to_vec();
        let mut scheduled = false;
        for component in &mut components {
            let requires_wallet = component.accounting_mode().requires_wallet();
            let FrozenComponentPricingV1::Ready(price) = &mut component.pricing else {
                continue;
            };
            scheduled |= match &price.rate_card {
                FrozenRateCardAny::V2(card) => card.pricing.payload().scheduled.is_some(),
                FrozenRateCardAny::V3(card) => card.schedule().is_some(),
            };
            let card = price
                .calculation_card(&component.identity, rating.pricing_at())
                .map_err(|_| DispatchPricingAdmissionError::ComponentNotReady)?;
            let mut issues = Vec::new();
            for fact in known_facts
                .iter()
                .filter(|fact| fact.component_id == component.identity.component_id)
            {
                if let Err(reason) = card.pricing.select_price_for_dispatch(
                    rating.pricing_at(),
                    fact.selector,
                    fact.tier_basis_quantity,
                    fact.image_spec.as_ref(),
                ) {
                    if requires_wallet {
                        return Err(DispatchPricingAdmissionError::KnownPriceUnavailable(reason));
                    }
                    issues.push(KnownDispatchPriceIssueV1 {
                        fact: fact.clone(),
                        reason,
                    });
                }
            }
            issues.sort_by_key(|issue| issue.fact.selector);
            price.dispatch_price_issues = issues;
        }
        let valid_until = if scheduled {
            let next_second = rating
                .pricing_at()
                .checked_div(1000)
                .and_then(|v| v.checked_add(1))
                .and_then(|v| v.checked_mul(1000))
                .ok_or(DispatchPricingAdmissionError::InvalidBoundary)?;
            Some(valid_until.map_or(next_second, |v| v.min(next_second)))
        } else {
            valid_until
        };
        let rating = RatingContextV5::try_new(
            rating.request_id(),
            rating.pricing_at(),
            rating.account_currency().cloned(),
            components,
        )
        .map_err(|_| DispatchPricingAdmissionError::ComponentNotReady)?;
        Ok(Self {
            rating,
            credit,
            valid_until,
            known_facts: known_facts.to_vec(),
        })
    }

    pub fn requires_refresh(&self, dispatch_at: i64) -> bool {
        dispatch_at < self.rating.pricing_at()
            || self.valid_until.is_some_and(|at| dispatch_at >= at)
    }

    pub fn known_facts(&self) -> &[KnownDispatchPriceFactV3] {
        &self.known_facts
    }
}

#[cfg(test)]
mod tests;
