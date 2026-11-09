//! Counts and elapsed driver/queue time from the existing production observer.
use cyder_database::runtime::{
    DatabaseRuntime,
    observation::{
        DatabaseObservationScope, DatabaseObservationSink, DatabaseOperationObservation,
    },
};
use std::sync::Arc;
struct CountsOnly;
impl DatabaseObservationSink for CountsOnly {
    fn completed(&self, _: DatabaseOperationObservation) {}
}
pub fn scope(database: &DatabaseRuntime) -> DatabaseObservationScope {
    DatabaseObservationScope::new(database, uuid::Uuid::new_v4(), Arc::new(CountsOnly))
}
