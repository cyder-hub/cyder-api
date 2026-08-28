use thiserror::Error;

use {
    crate::db_object_no_default,
    crate::error::PersistenceError,
    cyder_domain::cost::promotion::{
        PromotionMetadata, PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot,
        PromotionTarget, PromotionValidationError,
    },
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = promotion)]
    pub struct PromotionRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) description: Option<String>,
        pub(crate) scope: String,
        pub(crate) provider_id: Option<i64>,
        pub(crate) model_id: Option<i64>,
        pub(crate) multiplier_ppm: i64,
        pub(crate) starts_at: i64,
        pub(crate) ends_at: Option<i64>,
        pub(crate) revision: i64,
        pub(crate) cancelled_at: Option<i64>,
        pub(crate) terminated_at: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPromotion {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub revision: i64,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PersistedPromotion {
    pub fn snapshot(&self) -> PromotionSnapshot {
        PromotionSnapshot::try_new(
            self.id,
            self.revision,
            self.target,
            self.multiplier,
            self.starts_at,
            self.ends_at,
            self.cancelled_at,
            self.terminated_at,
        )
        .expect("persisted Promotion passed schema and repository validation")
    }

    pub fn phase_at(&self, now: i64) -> Result<PromotionPhase, PromotionValidationError> {
        self.snapshot().phase_at(now)
    }
}

#[derive(Clone, Debug)]
pub struct CreatePromotionInput {
    pub promotion_id: i64,
    pub metadata: PromotionMetadata,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct UpdatePromotionInput {
    pub promotion_id: i64,
    pub expected_revision: i64,
    pub metadata: PromotionMetadata,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
pub struct PromotionLifecycleInput {
    pub promotion_id: i64,
    pub expected_revision: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PromotionListFilter {
    pub scope: Option<PromotionScope>,
    pub target: Option<PromotionTarget>,
    pub phase: Option<PromotionPhase>,
    pub active_at: Option<i64>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromotionPage {
    pub total: i64,
    pub items: Vec<PersistedPromotion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromotionWriteReceipt {
    pub promotion_id: i64,
    pub target: PromotionTarget,
    pub revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromotionMissingTarget {
    Promotion(i64),
    Provider(i64),
    Model(i64),
}

#[derive(Debug, Error)]
pub enum PromotionRepositoryError {
    #[error(transparent)]
    Validation(#[from] PromotionValidationError),
    #[error("Promotion resource not found: {0:?}")]
    NotFound(PromotionMissingTarget),
    #[error("Promotion {promotion_id} revision conflict; expected {expected}")]
    RevisionConflict { promotion_id: i64, expected: i64 },
    #[error("Promotion overlaps another non-cancelled interval for target {target:?}")]
    TimelineConflict { target: PromotionTarget },
    #[error("Promotion state conflict during {operation}: {reason}")]
    StateConflict {
        operation: &'static str,
        reason: &'static str,
    },
    #[error("Promotion interval cannot start before transaction time")]
    BackdatedStart,
    #[error("Promotion database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for PromotionRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

pub struct PromotionRepository;

/// A target timeline is loaded in one set-based statement regardless of length.
pub const PROMOTION_TIMELINE_QUERY_COUNT: usize = 1;

/// Promotion list filtering and paging use one set-based parent statement.
pub const PROMOTION_LIST_QUERY_COUNT: usize = 1;

mod mapping;
mod repository;

use mapping::{decode_row, target_columns, validate_interval};
use repository::db_error;

#[cfg(test)]
mod tests;
