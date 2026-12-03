use chrono::{Datelike, NaiveDate};

use super::FxError;
use crate::{
    cost::rate_card::CurrencyCode,
    fx::{FxRatio, triangulate_common_base},
};

pub const MAX_MANUAL_REASON_CHARS_: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxSource {
    Ecb,
    Manual,
    Preset,
}
impl FxSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ecb => "ECB",
            Self::Manual => "MANUAL",
            Self::Preset => "PRESET",
        }
    }
}

/// A fully validated candidate contains neither identity nor adoption time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactCandidate {
    ratio: FxRatio,
    source: FxSource,
    provider_date: Option<NaiveDate>,
    manual_reason: Option<String>,
}
impl FxFactCandidate {
    pub fn preset() -> Self {
        Self {
            // Same-day ECB EUR legs on 2026-12-01: 7.2691 CNY and 1.0907 USD.
            ratio: FxRatio::try_new(72691, 10907).expect("fixed positive preset ratio"),
            source: FxSource::Preset,
            provider_date: None,
            manual_reason: None,
        }
    }

    /// Only the two required, same-date EUR legs may form an ECB candidate.
    pub fn ecb(
        usd_date: NaiveDate,
        usd_per_eur: FxRatio,
        cny_date: NaiveDate,
        cny_per_eur: FxRatio,
    ) -> Result<Self, FxError> {
        if usd_date != cny_date || !(1..=9999).contains(&usd_date.year()) {
            return Err(FxError::InvalidFact("ECB leg dates differ"));
        }
        Ok(Self {
            ratio: triangulate_common_base(usd_per_eur, cny_per_eur)?,
            source: FxSource::Ecb,
            provider_date: Some(usd_date),
            manual_reason: None,
        })
    }

    pub fn manual(ratio: FxRatio, reason: Option<&str>) -> Result<Self, FxError> {
        let reason = reason.map(str::trim).filter(|s| !s.is_empty());
        if reason.is_some_and(|s| s.chars().count() > MAX_MANUAL_REASON_CHARS_ || s.contains('\0'))
        {
            return Err(FxError::InvalidFact("manual reason"));
        }
        Ok(Self {
            ratio,
            source: FxSource::Manual,
            provider_date: None,
            manual_reason: reason.map(str::to_owned),
        })
    }

    /// The eight-column storage decoder shares the same closed source contract.
    pub fn from_storage(
        ratio: FxRatio,
        source: FxSource,
        provider_date: Option<NaiveDate>,
        manual_reason: Option<&str>,
    ) -> Result<Self, FxError> {
        match source {
            FxSource::Ecb
                if provider_date.is_some_and(|date| (1..=9999).contains(&date.year()))
                    && manual_reason.is_none() =>
            {
                Ok(Self {
                    ratio,
                    source,
                    provider_date,
                    manual_reason: None,
                })
            }
            FxSource::Manual if provider_date.is_none() => {
                let candidate = Self::manual(ratio, manual_reason)?;
                if candidate.manual_reason() != manual_reason {
                    return Err(FxError::InvalidFact("noncanonical stored manual reason"));
                }
                Ok(candidate)
            }
            FxSource::Preset if provider_date.is_none() && manual_reason.is_none() => {
                let candidate = Self::preset();
                if ratio != candidate.ratio() {
                    return Err(FxError::InvalidFact("stored preset ratio"));
                }
                Ok(candidate)
            }
            _ => Err(FxError::InvalidFact("source metadata")),
        }
    }

    pub const fn ratio(&self) -> FxRatio {
        self.ratio
    }
    pub const fn source(&self) -> FxSource {
        self.source
    }
    pub const fn provider_date(&self) -> Option<NaiveDate> {
        self.provider_date
    }
    pub fn manual_reason(&self) -> Option<&str> {
        self.manual_reason.as_deref()
    }

    /// Compare only with the current fact: historical A must not hide A→B→A.
    /// An ECB provider date alone is not a new business value.
    pub fn same_business_content(&self, other: &Self) -> bool {
        self.ratio == other.ratio
            && self.source == other.source
            && self.manual_reason == other.manual_reason
    }
}

/// Exactly one immutable positive USD→CNY version; reverse rates are derived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateFact {
    id: i64,
    candidate: FxFactCandidate,
    effective_at: i64,
}
impl FxRateFact {
    /// `effective_at` is the server's validated adoption time, never provider time.
    pub fn try_new(
        id: i64,
        candidate: FxFactCandidate,
        effective_at: i64,
    ) -> Result<Self, FxError> {
        if id <= 0 || effective_at < 0 {
            return Err(FxError::InvalidFact("identity or adoption time"));
        }
        Ok(Self {
            id,
            candidate,
            effective_at,
        })
    }
    pub const fn id(&self) -> i64 {
        self.id
    }
    pub const fn base_currency(&self) -> &'static str {
        "USD"
    }
    pub const fn quote_currency(&self) -> &'static str {
        "CNY"
    }
    pub fn candidate(&self) -> &FxFactCandidate {
        &self.candidate
    }
    pub const fn effective_at(&self) -> i64 {
        self.effective_at
    }
    pub fn is_effective_at(&self, pricing_at: i64) -> bool {
        pricing_at >= self.effective_at
    }
    /// Even an identity conversion is available only through an existing fact.
    pub fn ratio_for(&self, base: &CurrencyCode, quote: &CurrencyCode) -> Result<FxRatio, FxError> {
        match (base.as_str(), quote.as_str()) {
            ("USD", "CNY") => Ok(self.candidate.ratio),
            ("CNY", "USD") => Ok(self.candidate.ratio.inverse()),
            ("USD", "USD") | ("CNY", "CNY") => Ok(FxRatio::same_currency()),
            _ => Err(FxError::InvalidFact("unsupported currency pair")),
        }
    }
}
