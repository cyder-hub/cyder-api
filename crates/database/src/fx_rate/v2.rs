//! Current29 immutable USD/CNY facts and the shared automatic setting.
use chrono::NaiveDate;
use cyder_domain::fx::{
    FxRatio,
    v2::{FxErrorV2, FxFactCandidateV2, FxRateFactV2, FxSourceV2},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

#[path = "v2/repository.rs"]
mod repository;
pub use repository::*;

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct FxRateFactRowV2 {
    #[diesel(sql_type = BigInt)]
    pub id: i64,
    #[diesel(sql_type = Text)]
    pub base_currency: String,
    #[diesel(sql_type = Text)]
    pub quote_currency: String,
    #[diesel(sql_type = BigInt)]
    pub rate_numerator: i64,
    #[diesel(sql_type = BigInt)]
    pub rate_denominator: i64,
    #[diesel(sql_type = Text)]
    pub source: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub provider_date: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub manual_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    pub effective_at: i64,
}

impl TryFrom<FxRateFactRowV2> for FxRateFactV2 {
    type Error = FxErrorV2;
    fn try_from(row: FxRateFactRowV2) -> Result<Self, Self::Error> {
        if row.base_currency != "USD" || row.quote_currency != "CNY" {
            return Err(FxErrorV2::InvalidFact("stored currency pair"));
        }
        let source = match row.source.as_str() {
            "ECB" => FxSourceV2::Ecb,
            "MANUAL" => FxSourceV2::Manual,
            _ => return Err(FxErrorV2::InvalidFact("stored source")),
        };
        let date = row
            .provider_date
            .map(|s| {
                let date = NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                    .map_err(|_| FxErrorV2::InvalidFact("provider date"))?;
                if date.format("%Y-%m-%d").to_string() != s {
                    return Err(FxErrorV2::InvalidFact("noncanonical provider date"));
                }
                Ok(date)
            })
            .transpose()?;
        Self::try_new(
            row.id,
            FxFactCandidateV2::from_storage(
                FxRatio::try_new(row.rate_numerator, row.rate_denominator)?,
                source,
                date,
                row.manual_reason.as_deref(),
            )?,
            row.effective_at,
        )
    }
}
impl From<&FxRateFactV2> for FxRateFactRowV2 {
    fn from(fact: &FxRateFactV2) -> Self {
        let candidate = fact.candidate();
        Self {
            id: fact.id(),
            base_currency: fact.base_currency().into(),
            quote_currency: fact.quote_currency().into(),
            rate_numerator: candidate.ratio().numerator(),
            rate_denominator: candidate.ratio().denominator(),
            source: candidate.source().as_str().into(),
            provider_date: candidate.provider_date().map(|d| d.to_string()),
            manual_reason: candidate.manual_reason().map(str::to_owned),
            effective_at: fact.effective_at(),
        }
    }
}

#[cfg(test)]
#[path = "v2/tests.rs"]
mod tests;
