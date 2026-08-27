use std::collections::BTreeSet;

use chrono::NaiveDate;
use thiserror::Error;

use crate::{
    domain::cost::rate_card::CurrencyCode,
    schema::enum_def::{FxObservationKind, FxRateDerivation, FxRateProvider},
};

use super::FxRatio;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FxRatePair {
    base: CurrencyCode,
    quote: CurrencyCode,
}

impl FxRatePair {
    pub fn try_new(base: CurrencyCode, quote: CurrencyCode) -> Result<Self, FxCandidateError> {
        if base == quote {
            return Err(FxCandidateError::SameCurrencyFact);
        }
        Ok(Self { base, quote })
    }

    pub fn base(&self) -> &CurrencyCode {
        &self.base
    }

    pub fn quote(&self) -> &CurrencyCode {
        &self.quote
    }

    pub fn inverse(&self) -> Self {
        Self {
            base: self.quote.clone(),
            quote: self.base.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactCandidate {
    pair: FxRatePair,
    ratio: FxRatio,
    derivation: FxRateDerivation,
    parent_ordinals: Vec<u16>,
}

impl FxFactCandidate {
    pub fn try_new(
        pair: FxRatePair,
        ratio: FxRatio,
        derivation: FxRateDerivation,
        parent_ordinals: Vec<u16>,
    ) -> Result<Self, FxCandidateError> {
        let valid_parent_count = match derivation {
            FxRateDerivation::Direct => parent_ordinals.is_empty(),
            FxRateDerivation::Inverse => parent_ordinals.len() == 1,
            FxRateDerivation::Triangulated => parent_ordinals.len() == 2,
        };
        if !valid_parent_count {
            return Err(FxCandidateError::InvalidDerivationParents);
        }
        Ok(Self {
            pair,
            ratio,
            derivation,
            parent_ordinals,
        })
    }

    pub fn pair(&self) -> &FxRatePair {
        &self.pair
    }

    pub const fn ratio(&self) -> FxRatio {
        self.ratio
    }

    pub const fn derivation(&self) -> FxRateDerivation {
        self.derivation
    }

    pub fn parent_ordinals(&self) -> &[u16] {
        &self.parent_ordinals
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxObservationCandidate {
    kind: FxObservationKind,
    provider: Option<FxRateProvider>,
    provider_date: Option<NaiveDate>,
    server_local_date: NaiveDate,
    observed_at_ms: i64,
    facts: Vec<FxFactCandidate>,
}

impl FxObservationCandidate {
    pub fn automatic(
        provider: FxRateProvider,
        provider_date: NaiveDate,
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        facts: Vec<FxFactCandidate>,
    ) -> Result<Self, FxCandidateError> {
        Self::try_new(
            FxObservationKind::Automatic,
            Some(provider),
            Some(provider_date),
            server_local_date,
            observed_at_ms,
            facts,
        )
    }

    pub fn manual(
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        fact: FxFactCandidate,
    ) -> Result<Self, FxCandidateError> {
        Self::manual_with_facts(server_local_date, observed_at_ms, vec![fact])
    }

    pub fn manual_with_facts(
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        facts: Vec<FxFactCandidate>,
    ) -> Result<Self, FxCandidateError> {
        Self::try_new(
            FxObservationKind::Manual,
            None,
            None,
            server_local_date,
            observed_at_ms,
            facts,
        )
    }

    fn try_new(
        kind: FxObservationKind,
        provider: Option<FxRateProvider>,
        provider_date: Option<NaiveDate>,
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        facts: Vec<FxFactCandidate>,
    ) -> Result<Self, FxCandidateError> {
        if observed_at_ms < 0 || facts.is_empty() {
            return Err(FxCandidateError::InvalidObservation);
        }
        let source_shape_is_valid = match kind {
            FxObservationKind::Automatic => provider.is_some() && provider_date.is_some(),
            FxObservationKind::Manual => provider.is_none() && provider_date.is_none(),
        };
        if !source_shape_is_valid {
            return Err(FxCandidateError::InvalidObservation);
        }
        let mut pairs = BTreeSet::new();
        for (ordinal, fact) in facts.iter().enumerate() {
            if !pairs.insert(fact.pair().clone())
                || fact
                    .parent_ordinals()
                    .iter()
                    .any(|parent| usize::from(*parent) >= ordinal)
            {
                return Err(FxCandidateError::InvalidObservation);
            }
        }
        Ok(Self {
            kind,
            provider,
            provider_date,
            server_local_date,
            observed_at_ms,
            facts,
        })
    }

    pub const fn kind(&self) -> FxObservationKind {
        self.kind
    }

    pub const fn provider(&self) -> Option<FxRateProvider> {
        self.provider
    }

    pub const fn provider_date(&self) -> Option<NaiveDate> {
        self.provider_date
    }

    pub const fn server_local_date(&self) -> NaiveDate {
        self.server_local_date
    }

    pub const fn observed_at_ms(&self) -> i64 {
        self.observed_at_ms
    }

    pub fn facts(&self) -> &[FxFactCandidate] {
        &self.facts
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxCandidateError {
    #[error("persisted FX facts must use different base and quote currencies")]
    SameCurrencyFact,
    #[error("FX derivation kind and parent ordinals disagree")]
    InvalidDerivationParents,
    #[error("FX observation candidate is empty, duplicated, time-invalid, or source-invalid")]
    InvalidObservation,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(base: &str, quote: &str) -> FxRatePair {
        FxRatePair::try_new(
            CurrencyCode::parse(base).unwrap(),
            CurrencyCode::parse(quote).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn observation_and_fact_candidates_preserve_source_and_derivation_shape() {
        let eur_usd = FxFactCandidate::try_new(
            pair("EUR", "USD"),
            FxRatio::try_new(5, 4).unwrap(),
            FxRateDerivation::Direct,
            vec![],
        )
        .unwrap();
        let eur_cny = FxFactCandidate::try_new(
            pair("EUR", "CNY"),
            FxRatio::try_new(35, 4).unwrap(),
            FxRateDerivation::Direct,
            vec![],
        )
        .unwrap();
        let usd_cny = FxFactCandidate::try_new(
            pair("USD", "CNY"),
            FxRatio::try_new(7, 1).unwrap(),
            FxRateDerivation::Triangulated,
            vec![0, 1],
        )
        .unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let observation = FxObservationCandidate::automatic(
            FxRateProvider::Ecb,
            date,
            date,
            1,
            vec![eur_usd, eur_cny, usd_cny],
        )
        .unwrap();
        assert_eq!(observation.kind(), FxObservationKind::Automatic);
        assert_eq!(observation.provider(), Some(FxRateProvider::Ecb));
        assert_eq!(observation.facts().len(), 3);
    }

    #[test]
    fn candidates_reject_same_currency_bad_parents_duplicates_and_invalid_time() {
        assert_eq!(
            FxRatePair::try_new(
                CurrencyCode::parse("USD").unwrap(),
                CurrencyCode::parse("USD").unwrap(),
            ),
            Err(FxCandidateError::SameCurrencyFact)
        );
        assert_eq!(
            FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::same_currency(),
                FxRateDerivation::Triangulated,
                vec![0],
            ),
            Err(FxCandidateError::InvalidDerivationParents)
        );

        let fact = FxFactCandidate::try_new(
            pair("USD", "CNY"),
            FxRatio::try_new(7, 1).unwrap(),
            FxRateDerivation::Direct,
            vec![],
        )
        .unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        assert_eq!(
            FxObservationCandidate::automatic(
                FxRateProvider::Ecb,
                date,
                date,
                1,
                vec![fact.clone(), fact],
            ),
            Err(FxCandidateError::InvalidObservation)
        );
    }
}
