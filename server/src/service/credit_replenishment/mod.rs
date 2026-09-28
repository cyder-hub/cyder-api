use std::time::Duration;

pub const CREDIT_REPLENISHMENT_TICK_INTERVAL: Duration = Duration::from_secs(60);
pub const CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT: usize = 100;

mod user;
pub(crate) use user::UserCreditReplenishmentService;
