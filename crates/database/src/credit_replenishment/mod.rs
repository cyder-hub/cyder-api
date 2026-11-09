//! User-owned plans. Configuration and current-cycle posting share
//! User → wallet → plan locks; immutable rule versions have no effective time.
mod repository;
pub(crate) mod rows;
mod scheduler;
pub(crate) mod transaction;

use crate::{error::PersistenceError, runtime::DatabaseRuntime};
use cyder_domain::credit::wallet::*;
use thiserror::Error;

pub use repository::{PlanSave, PlanToggle};
pub(crate) use rows::PlanRow;
pub use scheduler::{DueCursor, DuePlan, PlanMaintenance};

#[derive(Debug, Error)]
pub enum PlanRepositoryError {
    #[error(transparent)]
    Domain(#[from] CreditError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("User {0} does not exist")]
    UserNotFound(i64),
    #[error("User {0} has no replenishment plan")]
    PlanNotFound(i64),
}
type Error = PlanRepositoryError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanSnapshot {
    pub plan: CreditPlanState,
    pub version: CreditPlanVersion,
}
#[derive(Clone, Debug)]
pub struct PlanMutation {
    pub previous_version_id: Option<i64>,
    pub previous_enabled: Option<bool>,
    pub transaction_id: Option<i64>,
    pub snapshot: PlanSnapshot,
    pub wallet: CreditWallet,
    pub cycle: Option<CreditCycleFact>,
    pub granted_amount_picos: i64,
    pub changed: bool,
}

pub struct PlanRepository;
impl PlanRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        user_id: i64,
    ) -> Result<Option<PlanSnapshot>, Error> {
        repository::get(database, user_id).await
    }
}
