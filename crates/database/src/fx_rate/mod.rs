use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use super::error::PersistenceError;
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
    fx::{
        FxCandidateError, FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio,
        FxRatioError, MAX_FX_FACTS_PER_OBSERVATION, SUPPORTED_FX_CURRENCIES,
    },
};

mod repository;

pub const FX_OBSERVATION_QUERY_COUNT: usize = 2;
pub const FX_SAME_CURRENCY_RESOLVE_QUERY_COUNT: usize = 1;
pub const FX_PAIR_RESOLVE_QUERY_COUNT: usize = 1;
pub const MAX_FX_FACT_LIST_LIMIT: i64 = 200;
pub const FX_CURRENT_HISTORY_LIMIT: i64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxAutomaticObservationInput {
    candidate: FxObservationCandidate,
    published_at: i64,
    effective_at: i64,
    raw_sha256: [u8; 32],
}

impl FxAutomaticObservationInput {
    pub fn try_new(
        candidate: FxObservationCandidate,
        published_at: i64,
        effective_at: i64,
        raw_sha256: [u8; 32],
    ) -> Result<Self, FxRateRepositoryError> {
        if candidate.kind() != FxObservationKind::Automatic
            || candidate.facts().len() != MAX_FX_FACTS_PER_OBSERVATION
            || published_at < 0
            || published_at > candidate.observed_at_ms()
            || effective_at < 0
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "automatic observation timestamps or graph are invalid",
            ));
        }
        Ok(Self {
            candidate,
            published_at,
            effective_at,
            raw_sha256,
        })
    }

    pub fn candidate(&self) -> &FxObservationCandidate {
        &self.candidate
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxManualObservationInput {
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
        let reason = reason.into().trim().to_string();
        if observed_at < 0 || !(1..=500).contains(&reason.chars().count()) {
            return Err(FxRateRepositoryError::InvalidObservation(
                "manual observation time or reason is invalid",
            ));
        }
        let mut digest = Sha256::new();
        digest.update(b"cyder.fx-manual-operation.v1\0");
        digest.update(operation_id.as_bytes());
        let operation_sha256 = digest.finalize().into();
        let candidate = FxObservationCandidate::manual(
            server_local_date,
            observed_at,
            pair,
            ratio,
            operation_sha256,
        )?;
        Ok(Self { candidate, reason })
    }

    pub fn candidate(&self) -> &FxObservationCandidate {
        &self.candidate
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateFact {
    pub id: i64,
    pub observation_id: i64,
    pub ordinal: u16,
    pub candidate: FxFactCandidate,
    pub parent_fact_ids: Vec<i64>,
    pub effective_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateObservation {
    pub id: i64,
    pub candidate: FxObservationCandidate,
    pub published_at: Option<i64>,
    pub raw_sha256: Option<[u8; 32]>,
    pub manual_reason: Option<String>,
    pub facts: Vec<PersistedFxRateFact>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateSourceState {
    pub automatic_enabled: bool,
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
    pub observed_at: i64,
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
pub struct FxRatePairHistory {
    pub direct: Vec<FxRateFactListItem>,
    pub inverse: Vec<FxRateFactListItem>,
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
    pub provider: Option<FxRateProvider>,
    pub provider_date: Option<NaiveDate>,
    pub published_at: Option<i64>,
    pub observed_at: i64,
    pub effective_at: i64,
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

pub struct FxRateRepository;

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
