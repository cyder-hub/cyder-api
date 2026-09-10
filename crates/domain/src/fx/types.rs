use std::collections::BTreeMap;

use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    cost::rate_card::CurrencyCode,
    enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
};

use super::{FxRatio, triangulate_common_base};

pub const MAX_FX_FACTS_PER_OBSERVATION: usize = 10;
pub const SUPPORTED_FX_CURRENCIES: [&str; 5] = ["CNY", "USD", "JPY", "EUR", "GBP"];
const ECB_LEG_CURRENCIES: [&str; 4] = ["CNY", "USD", "JPY", "GBP"];
const ECB_CROSS_PAIRS: [(&str, &str); 6] = [
    ("CNY", "USD"),
    ("USD", "CNY"),
    ("JPY", "CNY"),
    ("JPY", "USD"),
    ("GBP", "CNY"),
    ("GBP", "USD"),
];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FxRatePair {
    base: CurrencyCode,
    quote: CurrencyCode,
}

impl FxRatePair {
    pub fn try_new(base: CurrencyCode, quote: CurrencyCode) -> Result<Self, FxCandidateError> {
        if !is_supported_currency(&base) || !is_supported_currency(&quote) {
            return Err(FxCandidateError::UnsupportedCurrency);
        }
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
            FxRateDerivation::Cross => parent_ordinals.len() == 2,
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
    business_sha256: [u8; 32],
}

impl FxObservationCandidate {
    /// Build the closed ten-Fact ECB settlement graph from exactly the four
    /// supported EUR legs. A larger external response must be fully parsed by
    /// the adapter before it selects these business legs.
    pub fn ecb(
        provider_date: NaiveDate,
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        eur_legs: &BTreeMap<CurrencyCode, FxRatio>,
    ) -> Result<Self, FxCandidateError> {
        if observed_at_ms < 0
            || eur_legs.len() != ECB_LEG_CURRENCIES.len()
            || ECB_LEG_CURRENCIES
                .iter()
                .any(|currency| !eur_legs.contains_key(&currency_code(currency)))
            || eur_legs
                .keys()
                .any(|currency| !ECB_LEG_CURRENCIES.contains(&currency.as_str()))
        {
            return Err(FxCandidateError::IncompleteEcbLegs);
        }

        let eur = currency_code("EUR");
        let mut facts = Vec::with_capacity(MAX_FX_FACTS_PER_OBSERVATION);
        let mut direct_ordinals = BTreeMap::new();
        for currency in ECB_LEG_CURRENCIES {
            let currency = currency_code(currency);
            let ordinal =
                u16::try_from(facts.len()).map_err(|_| FxCandidateError::InvalidObservation)?;
            direct_ordinals.insert(currency.clone(), ordinal);
            facts.push(FxFactCandidate::try_new(
                FxRatePair::try_new(eur.clone(), currency.clone())?,
                *eur_legs
                    .get(&currency)
                    .ok_or(FxCandidateError::IncompleteEcbLegs)?,
                FxRateDerivation::Direct,
                Vec::new(),
            )?);
        }
        for (base, quote) in ECB_CROSS_PAIRS {
            let base = currency_code(base);
            let quote = currency_code(quote);
            facts.push(FxFactCandidate::try_new(
                FxRatePair::try_new(base.clone(), quote.clone())?,
                triangulate_common_base(eur_legs[&base], eur_legs[&quote])
                    .map_err(|_| FxCandidateError::RatioOverflow)?,
                FxRateDerivation::Cross,
                vec![direct_ordinals[&base], direct_ordinals[&quote]],
            )?);
        }
        Self::automatic(
            FxRateProvider::Ecb,
            provider_date,
            server_local_date,
            observed_at_ms,
            facts,
        )
    }

    pub fn automatic(
        provider: FxRateProvider,
        provider_date: NaiveDate,
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        facts: Vec<FxFactCandidate>,
    ) -> Result<Self, FxCandidateError> {
        if provider != FxRateProvider::Ecb || observed_at_ms < 0 || !is_canonical_ecb_graph(&facts)
        {
            return Err(FxCandidateError::InvalidObservation);
        }
        let business_sha256 = automatic_business_sha256(
            provider,
            provider_date,
            server_local_date,
            &facts[..ECB_LEG_CURRENCIES.len()],
        );
        Ok(Self {
            kind: FxObservationKind::Automatic,
            provider: Some(provider),
            provider_date: Some(provider_date),
            server_local_date,
            observed_at_ms,
            facts,
            business_sha256,
        })
    }

    pub fn manual(
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        pair: FxRatePair,
        ratio: FxRatio,
        operation_sha256: [u8; 32],
    ) -> Result<Self, FxCandidateError> {
        let direct =
            FxFactCandidate::try_new(pair.clone(), ratio, FxRateDerivation::Direct, Vec::new())?;
        let inverse = FxFactCandidate::try_new(
            pair.inverse(),
            ratio.inverse(),
            FxRateDerivation::Inverse,
            vec![0],
        )?;
        Self::manual_with_facts(
            server_local_date,
            observed_at_ms,
            vec![direct, inverse],
            operation_sha256,
        )
    }

    pub fn manual_with_facts(
        server_local_date: NaiveDate,
        observed_at_ms: i64,
        facts: Vec<FxFactCandidate>,
        operation_sha256: [u8; 32],
    ) -> Result<Self, FxCandidateError> {
        if observed_at_ms < 0 || !is_canonical_manual_graph(&facts) {
            return Err(FxCandidateError::InvalidObservation);
        }
        Ok(Self {
            kind: FxObservationKind::Manual,
            provider: None,
            provider_date: None,
            server_local_date,
            observed_at_ms,
            facts,
            business_sha256: operation_sha256,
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

    pub const fn business_sha256(&self) -> &[u8; 32] {
        &self.business_sha256
    }
}

fn is_canonical_ecb_graph(facts: &[FxFactCandidate]) -> bool {
    if facts.len() != MAX_FX_FACTS_PER_OBSERVATION {
        return false;
    }
    let eur = currency_code("EUR");
    let mut legs = BTreeMap::new();
    for (ordinal, currency) in ECB_LEG_CURRENCIES.iter().enumerate() {
        let fact = &facts[ordinal];
        let currency = currency_code(currency);
        if fact.derivation != FxRateDerivation::Direct
            || !fact.parent_ordinals.is_empty()
            || fact.pair.base != eur
            || fact.pair.quote != currency
        {
            return false;
        }
        legs.insert(currency, fact.ratio);
    }
    let Ok(expected) = CrossGraph::from_legs(&legs) else {
        return false;
    };
    facts[ECB_LEG_CURRENCIES.len()..] == expected.facts
}

struct CrossGraph {
    facts: Vec<FxFactCandidate>,
}

impl CrossGraph {
    fn from_legs(legs: &BTreeMap<CurrencyCode, FxRatio>) -> Result<Self, FxCandidateError> {
        let direct_ordinals = ECB_LEG_CURRENCIES
            .iter()
            .enumerate()
            .map(|(ordinal, currency)| (currency_code(currency), ordinal as u16))
            .collect::<BTreeMap<_, _>>();
        let mut facts = Vec::with_capacity(ECB_CROSS_PAIRS.len());
        for (base, quote) in ECB_CROSS_PAIRS {
            let base = currency_code(base);
            let quote = currency_code(quote);
            facts.push(FxFactCandidate::try_new(
                FxRatePair::try_new(base.clone(), quote.clone())?,
                triangulate_common_base(legs[&base], legs[&quote])
                    .map_err(|_| FxCandidateError::RatioOverflow)?,
                FxRateDerivation::Cross,
                vec![direct_ordinals[&base], direct_ordinals[&quote]],
            )?);
        }
        Ok(Self { facts })
    }
}

fn is_canonical_manual_graph(facts: &[FxFactCandidate]) -> bool {
    facts.len() == 2
        && facts[0].derivation == FxRateDerivation::Direct
        && facts[0].parent_ordinals.is_empty()
        && facts[1].derivation == FxRateDerivation::Inverse
        && facts[1].parent_ordinals == [0]
        && facts[1].pair == facts[0].pair.inverse()
        && facts[1].ratio == facts[0].ratio.inverse()
}

fn automatic_business_sha256(
    provider: FxRateProvider,
    provider_date: NaiveDate,
    server_local_date: NaiveDate,
    direct_facts: &[FxFactCandidate],
) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(b"cyder.fx-observation.v1\0");
    digest.update(match provider {
        FxRateProvider::Ecb => b"ECB".as_slice(),
    });
    digest.update(provider_date.to_string().as_bytes());
    digest.update(server_local_date.to_string().as_bytes());
    for fact in direct_facts {
        digest.update(fact.pair.quote.as_str().as_bytes());
        digest.update(fact.ratio.numerator().to_be_bytes());
        digest.update(fact.ratio.denominator().to_be_bytes());
    }
    digest.finalize().into()
}

fn currency_code(value: &str) -> CurrencyCode {
    CurrencyCode::parse(value).expect("closed FX currencies belong to the ISO registry")
}

fn is_supported_currency(currency: &CurrencyCode) -> bool {
    SUPPORTED_FX_CURRENCIES.contains(&currency.as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum FxCandidateError {
    #[error("FX facts support only CNY, USD, JPY, EUR, and GBP")]
    UnsupportedCurrency,
    #[error("persisted FX facts must use different base and quote currencies")]
    SameCurrencyFact,
    #[error("FX derivation kind and parent ordinals disagree")]
    InvalidDerivationParents,
    #[error("ECB observation must contain exactly the four supported EUR legs")]
    IncompleteEcbLegs,
    #[error("FX graph ratio exceeds the supported integer range")]
    RatioOverflow,
    #[error("FX observation graph, time, or source shape is invalid")]
    InvalidObservation,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(base: &str, quote: &str) -> FxRatePair {
        FxRatePair::try_new(currency_code(base), currency_code(quote)).unwrap()
    }

    fn ecb_legs() -> BTreeMap<CurrencyCode, FxRatio> {
        [
            ("CNY", FxRatio::try_new(35, 4).unwrap()),
            ("USD", FxRatio::try_new(5, 4).unwrap()),
            ("JPY", FxRatio::try_new(175, 1).unwrap()),
            ("GBP", FxRatio::try_new(4, 5).unwrap()),
        ]
        .into_iter()
        .map(|(currency, ratio)| (currency_code(currency), ratio))
        .collect()
    }

    #[test]
    fn ecb_graph_is_the_closed_four_leg_six_cross_settlement_graph() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let observation = FxObservationCandidate::ecb(date, date, 1, &ecb_legs()).unwrap();
        assert_eq!(observation.facts().len(), 10);
        assert_eq!(observation.kind(), FxObservationKind::Automatic);
        assert_eq!(observation.provider(), Some(FxRateProvider::Ecb));
        assert_eq!(
            observation
                .facts()
                .iter()
                .map(|fact| format!("{}/{}", fact.pair().base(), fact.pair().quote()))
                .collect::<Vec<_>>(),
            [
                "EUR/CNY", "EUR/USD", "EUR/JPY", "EUR/GBP", "CNY/USD", "USD/CNY", "JPY/CNY",
                "JPY/USD", "GBP/CNY", "GBP/USD",
            ]
        );
        let usd_cny = &observation.facts()[5];
        assert_eq!(usd_cny.derivation(), FxRateDerivation::Cross);
        assert_eq!(usd_cny.parent_ordinals(), &[1, 0]);
        assert_eq!(usd_cny.ratio(), FxRatio::try_new(7, 1).unwrap());
    }

    #[test]
    fn ecb_requires_every_supported_leg_and_rejects_an_extra_business_leg() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let mut missing = ecb_legs();
        missing.remove(&currency_code("JPY"));
        assert_eq!(
            FxObservationCandidate::ecb(date, date, 1, &missing),
            Err(FxCandidateError::IncompleteEcbLegs)
        );
        let mut extra = ecb_legs();
        extra.insert(
            CurrencyCode::parse("CHF").unwrap(),
            FxRatio::same_currency(),
        );
        assert_eq!(
            FxObservationCandidate::ecb(date, date, 1, &extra),
            Err(FxCandidateError::IncompleteEcbLegs)
        );
    }

    #[test]
    fn automatic_idempotency_uses_normalized_business_legs_and_dates() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let first = FxObservationCandidate::ecb(date, date, 1, &ecb_legs()).unwrap();
        let later_fetch = FxObservationCandidate::ecb(date, date, 999, &ecb_legs()).unwrap();
        assert_eq!(first.business_sha256(), later_fetch.business_sha256());
        let next_date = NaiveDate::from_ymd_opt(2026, 8, 26).unwrap();
        let next = FxObservationCandidate::ecb(date, next_date, 999, &ecb_legs()).unwrap();
        assert_ne!(first.business_sha256(), next.business_sha256());
    }

    #[test]
    fn manual_graph_is_direct_then_inverse_without_fake_provider_metadata() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let observation = FxObservationCandidate::manual(
            date,
            9,
            pair("USD", "CNY"),
            FxRatio::try_new(29, 4).unwrap(),
            [7; 32],
        )
        .unwrap();
        assert_eq!(observation.kind(), FxObservationKind::Manual);
        assert_eq!(observation.provider(), None);
        assert_eq!(observation.provider_date(), None);
        assert_eq!(observation.facts().len(), 2);
        assert_eq!(observation.facts()[1].parent_ordinals(), &[0]);
        assert_eq!(
            observation.facts()[1].ratio(),
            FxRatio::try_new(4, 29).unwrap()
        );
    }

    #[test]
    fn pairs_reject_identity_and_currencies_outside_the_closed_fx_set() {
        assert_eq!(
            FxRatePair::try_new(currency_code("USD"), currency_code("USD")),
            Err(FxCandidateError::SameCurrencyFact)
        );
        assert_eq!(
            FxRatePair::try_new(CurrencyCode::parse("CHF").unwrap(), currency_code("USD")),
            Err(FxCandidateError::UnsupportedCurrency)
        );
    }

    #[test]
    fn rehydration_rejects_reordered_parent_graphs() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let valid = FxObservationCandidate::ecb(date, date, 1, &ecb_legs()).unwrap();
        let mut invalid = valid.facts().to_vec();
        invalid.swap(4, 5);
        assert_eq!(
            FxObservationCandidate::automatic(FxRateProvider::Ecb, date, date, 1, invalid),
            Err(FxCandidateError::InvalidObservation)
        );
    }

    #[test]
    fn ecb_cross_overflow_fails_before_an_observation_can_exist() {
        let date = NaiveDate::from_ymd_opt(2026, 8, 25).unwrap();
        let mut legs = ecb_legs();
        legs.insert(currency_code("CNY"), FxRatio::try_new(i64::MAX, 1).unwrap());
        legs.insert(currency_code("USD"), FxRatio::try_new(1, i64::MAX).unwrap());
        assert_eq!(
            FxObservationCandidate::ecb(date, date, 1, &legs),
            Err(FxCandidateError::RatioOverflow)
        );
    }
}
