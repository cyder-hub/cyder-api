use chrono::NaiveDate;

use super::FxErrorV2;
use crate::{
    cost::rate_card::CurrencyCode,
    fx::{FxRatio, triangulate_common_base},
};

pub const MAX_MANUAL_REASON_CHARS_V2: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxSourceV2 {
    Ecb,
    Manual,
}
impl FxSourceV2 {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ecb => "ECB",
            Self::Manual => "MANUAL",
        }
    }
}

/// A fully validated candidate contains neither identity nor adoption time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactCandidateV2 {
    ratio: FxRatio,
    source: FxSourceV2,
    provider_date: Option<NaiveDate>,
    manual_reason: Option<String>,
}
impl FxFactCandidateV2 {
    /// Only the two required, same-date EUR legs may form an ECB candidate.
    pub fn ecb(
        usd_date: NaiveDate,
        usd_per_eur: FxRatio,
        cny_date: NaiveDate,
        cny_per_eur: FxRatio,
    ) -> Result<Self, FxErrorV2> {
        if usd_date != cny_date {
            return Err(FxErrorV2::InvalidFact("ECB leg dates differ"));
        }
        Ok(Self {
            ratio: triangulate_common_base(usd_per_eur, cny_per_eur)?,
            source: FxSourceV2::Ecb,
            provider_date: Some(usd_date),
            manual_reason: None,
        })
    }

    pub fn manual(ratio: FxRatio, reason: Option<&str>) -> Result<Self, FxErrorV2> {
        let reason = reason.map(str::trim).filter(|s| !s.is_empty());
        if reason
            .is_some_and(|s| s.chars().count() > MAX_MANUAL_REASON_CHARS_V2 || s.contains('\0'))
        {
            return Err(FxErrorV2::InvalidFact("manual reason"));
        }
        Ok(Self {
            ratio,
            source: FxSourceV2::Manual,
            provider_date: None,
            manual_reason: reason.map(str::to_owned),
        })
    }

    /// The nine-column storage decoder shares the same closed source contract.
    pub fn from_storage(
        ratio: FxRatio,
        source: FxSourceV2,
        provider_date: Option<NaiveDate>,
        manual_reason: Option<&str>,
    ) -> Result<Self, FxErrorV2> {
        match source {
            FxSourceV2::Ecb if provider_date.is_some() && manual_reason.is_none() => Ok(Self {
                ratio,
                source,
                provider_date,
                manual_reason: None,
            }),
            FxSourceV2::Manual if provider_date.is_none() => {
                let candidate = Self::manual(ratio, manual_reason)?;
                if candidate.manual_reason() != manual_reason {
                    return Err(FxErrorV2::InvalidFact("noncanonical stored manual reason"));
                }
                Ok(candidate)
            }
            _ => Err(FxErrorV2::InvalidFact("source metadata")),
        }
    }

    pub const fn ratio(&self) -> FxRatio {
        self.ratio
    }
    pub const fn source(&self) -> FxSourceV2 {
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
pub struct FxRateFactV2 {
    id: i64,
    candidate: FxFactCandidateV2,
    effective_at: i64,
}
impl FxRateFactV2 {
    /// `effective_at` is the server's validated adoption time, never provider time.
    pub fn try_new(
        id: i64,
        candidate: FxFactCandidateV2,
        effective_at: i64,
    ) -> Result<Self, FxErrorV2> {
        if id <= 0 || effective_at < 0 {
            return Err(FxErrorV2::InvalidFact("identity or adoption time"));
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
    pub fn candidate(&self) -> &FxFactCandidateV2 {
        &self.candidate
    }
    pub const fn effective_at(&self) -> i64 {
        self.effective_at
    }
    pub fn is_effective_at(&self, pricing_at: i64) -> bool {
        pricing_at >= self.effective_at
    }
    /// Even an identity conversion is available only through an existing fact.
    pub fn ratio_for(
        &self,
        base: &CurrencyCode,
        quote: &CurrencyCode,
    ) -> Result<FxRatio, FxErrorV2> {
        match (base.as_str(), quote.as_str()) {
            ("USD", "CNY") => Ok(self.candidate.ratio),
            ("CNY", "USD") => Ok(self.candidate.ratio.inverse()),
            ("USD", "USD") | ("CNY", "CNY") => Ok(FxRatio::same_currency()),
            _ => Err(FxErrorV2::InvalidFact("unsupported currency pair")),
        }
    }
}
