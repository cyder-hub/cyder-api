use chrono::NaiveDate;
use thiserror::Error;
use uuid::Uuid;

use super::error::PersistenceError;
use {
    crate::schema::db_enum::{DbFxRateProvider, DbNullableFxRateProvider},
    cyder_domain::cost::rate_card::CurrencyCode,
    cyder_domain::enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
    cyder_domain::fx::{
        FxCandidateError, FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio,
        FxRatioError,
    },
};

mod mapping;
mod repository;

#[cfg(test)]
use mapping::fact_fingerprint;
use mapping::{validate_fact_count, validate_sha256};

pub const FX_OBSERVATION_QUERY_COUNT: usize = 2;
pub const FX_SAME_CURRENCY_RESOLVE_QUERY_COUNT: usize = 2;
pub const FX_PAIR_RESOLVE_QUERY_COUNT: usize = 3;
pub const MAX_FX_FACTS_PER_OBSERVATION: usize = 1_024;
pub const MAX_FX_FACT_LIST_LIMIT: i64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxAutomaticObservationInput {
    candidate: FxObservationCandidate,
    published_at: i64,
    effective_at: i64,
    source_fingerprint: String,
    raw_sha256: Option<String>,
}

impl FxAutomaticObservationInput {
    pub fn try_new(
        candidate: FxObservationCandidate,
        published_at: i64,
        effective_at: i64,
        source_fingerprint: impl Into<String>,
        raw_sha256: Option<String>,
    ) -> Result<Self, FxRateRepositoryError> {
        if candidate.kind() != FxObservationKind::Automatic
            || published_at < 0
            || published_at > candidate.observed_at_ms()
            || effective_at < 0
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "automatic observation timestamps or source shape are invalid",
            ));
        }
        validate_fact_count(candidate.facts().len())?;
        let source_fingerprint = source_fingerprint.into();
        validate_sha256("source fingerprint", &source_fingerprint)?;
        if let Some(raw_sha256) = &raw_sha256 {
            validate_sha256("raw response fingerprint", raw_sha256)?;
        }
        Ok(Self {
            candidate,
            published_at,
            effective_at,
            source_fingerprint,
            raw_sha256,
        })
    }

    pub fn candidate(&self) -> &FxObservationCandidate {
        &self.candidate
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxManualObservationInput {
    operation_id: Uuid,
    candidate: FxObservationCandidate,
    reason: String,
}

impl FxManualObservationInput {
    pub fn try_new(
        operation_id: Uuid,
        pair: FxRatePair,
        ratio: FxRatio,
        reason: impl Into<String>,
        observed_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<Self, FxRateRepositoryError> {
        if observed_at < 0 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "manual observation time is invalid",
            ));
        }
        let reason = reason.into().trim().to_string();
        if !(1..=500).contains(&reason.chars().count()) {
            return Err(FxRateRepositoryError::InvalidObservation(
                "manual reason must contain between 1 and 500 Unicode scalars",
            ));
        }
        let direct =
            FxFactCandidate::try_new(pair.clone(), ratio, FxRateDerivation::Direct, Vec::new())?;
        let inverse = FxFactCandidate::try_new(
            pair.inverse(),
            ratio.inverse(),
            FxRateDerivation::Inverse,
            vec![0],
        )?;
        let candidate = FxObservationCandidate::manual_with_facts(
            server_local_date,
            observed_at,
            vec![direct, inverse],
        )?;
        Ok(Self {
            operation_id,
            candidate,
            reason,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateFact {
    pub id: i64,
    pub observation_id: i64,
    pub candidate: FxFactCandidate,
    pub parent_fact_ids: Vec<i64>,
    pub provider_date: NaiveDate,
    pub published_at: i64,
    pub effective_at: i64,
    pub fingerprint: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateObservation {
    pub id: i64,
    pub candidate: FxObservationCandidate,
    pub database_provider: FxRateProvider,
    pub database_provider_date: NaiveDate,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub identity_fingerprint: String,
    pub raw_sha256: Option<String>,
    pub manual_reason: Option<String>,
    pub created_at: i64,
    pub facts: Vec<PersistedFxRateFact>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateSourceState {
    pub automatic_enabled: bool,
    pub active_provider: FxRateProvider,
    pub pending_provider: Option<FxRateProvider>,
    pub manual_override: bool,
    pub revision: i64,
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_code: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendFxObservationResult {
    pub observation: PersistedFxRateObservation,
    pub source_state: PersistedFxRateSourceState,
    pub created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxRateFactCursor {
    pub created_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateFactListItem {
    pub fact: PersistedFxRateFact,
    pub observation: PersistedFxRateObservation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateFactListPage {
    pub items: Vec<FxRateFactListItem>,
    pub next_cursor: Option<FxRateFactCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateSnapshot {
    pub source_currency: CurrencyCode,
    pub account_currency: CurrencyCode,
    pub ratio: FxRatio,
    pub fact_id: i64,
    pub observation_id: i64,
    pub derivation: Option<FxRateDerivation>,
    pub readiness_anchor_only: bool,
    pub provider: FxRateProvider,
    pub provider_date: NaiveDate,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub created_at: i64,
}

impl FxRateSnapshot {
    pub fn convert_picos(&self, source_amount_picos: i64) -> Result<i64, FxRateRepositoryError> {
        self.ratio
            .convert_picos(source_amount_picos)
            .map_err(FxRateRepositoryError::Conversion)
    }
}

#[derive(Debug, Error)]
pub enum FxRateRepositoryError {
    #[error(transparent)]
    Candidate(#[from] FxCandidateError),
    #[error("invalid FX observation: {0}")]
    InvalidObservation(&'static str),
    #[error("FX observation idempotency key was replayed with different content")]
    ContentConflict,
    #[error("FX source revision conflict; expected {expected}, actual {actual}")]
    SourceRevisionConflict { expected: i64, actual: i64 },
    #[error("automatic FX source is disabled")]
    AutomaticSourceDisabled,
    #[error("FX provider does not match the active or pending source")]
    SourceProviderConflict,
    #[error("FX fact cursor does not identify a persisted fact")]
    CursorNotFound,
    #[error("no persisted FX fact is available at pricing time {pricing_at}")]
    GlobalRateMissing { pricing_at: i64 },
    #[error(
        "no persisted FX fact exists for {base_currency}/{quote_currency} at pricing time {pricing_at}"
    )]
    PairMissing {
        base_currency: String,
        quote_currency: String,
        pricing_at: i64,
    },
    #[error("persisted FX integrity violation: {0}")]
    Integrity(String),
    #[error(transparent)]
    Conversion(#[from] FxRatioError),
    #[error("FX database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for FxRateRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> FxRateRepositoryError {
    FxRateRepositoryError::Database { operation, source }
}

fn integrity(message: impl Into<String>) -> FxRateRepositoryError {
    FxRateRepositoryError::Integrity(message.into())
}

pub struct FxRateRepository;

#[cfg(test)]
mod tests;
