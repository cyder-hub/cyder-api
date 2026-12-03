//! Native immutable USD/CNY facts and the shared automatic setting.
use chrono::NaiveDate;
use cyder_domain::fx::{FxError, FxFactCandidate, FxRateFact, FxRatio, FxSource};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

mod repository;
pub use repository::*;

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName)]
pub struct FxRateFactRow {
    #[diesel(sql_type = BigInt)]
    pub id: i64,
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

impl TryFrom<FxRateFactRow> for FxRateFact {
    type Error = FxError;
    fn try_from(row: FxRateFactRow) -> Result<Self, Self::Error> {
        if row.quote_currency != "CNY" {
            return Err(FxError::InvalidFact("stored currency pair"));
        }
        let source = match row.source.as_str() {
            "ECB" => FxSource::Ecb,
            "MANUAL" => FxSource::Manual,
            "PRESET" => FxSource::Preset,
            _ => return Err(FxError::InvalidFact("stored source")),
        };
        let date = row
            .provider_date
            .map(|s| {
                let date = NaiveDate::parse_from_str(&s, "%Y-%m-%d")
                    .map_err(|_| FxError::InvalidFact("provider date"))?;
                if date.format("%Y-%m-%d").to_string() != s {
                    return Err(FxError::InvalidFact("noncanonical provider date"));
                }
                Ok(date)
            })
            .transpose()?;
        Self::try_new(
            row.id,
            FxFactCandidate::from_storage(
                FxRatio::try_new(row.rate_numerator, row.rate_denominator)?,
                source,
                date,
                row.manual_reason.as_deref(),
            )?,
            row.effective_at,
        )
    }
}
impl From<&FxRateFact> for FxRateFactRow {
    fn from(fact: &FxRateFact) -> Self {
        let candidate = fact.candidate();
        Self {
            id: fact.id(),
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
mod tests;
