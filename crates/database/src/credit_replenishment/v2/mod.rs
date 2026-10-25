//! Current29 User-owned plans. Configuration and current-cycle posting share
//! User → wallet → plan locks; immutable rule versions have no effective time.
mod repository;
pub(crate) mod rows;
mod scheduler;
pub(crate) mod transaction;

use crate::{error::PersistenceError, runtime::DatabaseRuntime};
use cyder_domain::credit::v2::*;
use thiserror::Error;

pub use repository::{PlanSaveV2, PlanToggleV2};
pub(crate) use rows::PlanRowV2;
pub use scheduler::{DueCursorV2, DuePlanV2, PlanMaintenanceV2};

#[derive(Debug, Error)]
pub enum PlanRepositoryErrorV2 {
    #[error(transparent)]
    Domain(#[from] CreditErrorV2),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("User {0} does not exist")]
    UserNotFound(i64),
    #[error("User {0} has no replenishment plan")]
    PlanNotFound(i64),
}
type Error = PlanRepositoryErrorV2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSnapshotV2 {
    pub plan: CreditPlanStateV2,
    pub version: CreditPlanVersionV2,
}
#[derive(Clone, Debug)]
pub struct PlanMutationV2 {
    pub previous_version_id: Option<i64>,
    pub previous_enabled: Option<bool>,
    pub transaction_id: Option<i64>,
    pub snapshot: PlanSnapshotV2,
    pub wallet: CreditWalletV2,
    pub cycle: Option<CreditCycleFactV2>,
    pub granted_amount_picos: i64,
    pub changed: bool,
}

pub struct PlanRepositoryV2;
impl PlanRepositoryV2 {
    pub async fn get(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<Option<PlanSnapshotV2>, Error> {
        repository::get(database, user_id).await
    }
}
