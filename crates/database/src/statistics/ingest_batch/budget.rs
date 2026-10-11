//! Multi-request cooperative budget. Checks happen between SQL operations;
//! SQLite statements already running are still drained by their runtime owner.
use crate::error::PersistenceError;
use std::time::{Duration, Instant};

tokio::task_local! { static DEADLINE: Option<Instant>; }

pub(super) async fn scope<T>(
    duration: Option<Duration>,
    operation: impl std::future::Future<Output = T>,
) -> T {
    DEADLINE
        .scope(duration.map(|d| Instant::now() + d), operation)
        .await
}

pub(in crate::statistics) fn check() -> Result<(), PersistenceError> {
    if DEADLINE
        .try_with(|deadline| deadline.is_some_and(|at| Instant::now() >= at))
        .unwrap_or(false)
    {
        Err(PersistenceError::StatisticsBatchBudgetExceeded)
    } else {
        Ok(())
    }
}

pub(in crate::statistics) fn check_diesel() -> diesel::result::QueryResult<()> {
    check().map_err(|error| diesel::result::Error::QueryBuilderError(Box::new(error)))
}
