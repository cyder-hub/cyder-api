//! Instance-owned, test-support-only observations of actual Diesel events.
//! No SQL, bindings, source text or connection credentials are retained.
use super::{DatabaseRuntime, RuntimeConnection};
use diesel::connection::{Instrumentation, InstrumentationEvent};
use diesel_async::AsyncConnection;
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Debug, Default, Serialize)]
pub struct DatabaseMeasurementSnapshot {
    pub queries: u64,
    pub reads: u64,
    pub writes: u64,
    pub transaction_statements: u64,
    pub cache_preparations: u64,
    pub transaction_begins: u64,
    pub transaction_commits: u64,
    pub transaction_rollbacks: u64,
    pub query_errors: u64,
    /// Opaque Diesel debug formatting can fail when a query-builder budget
    /// expires. Keep that observation unclassified instead of panicking.
    pub query_format_errors: u64,
    pub query_elapsed_us: u128,
    pub read_elapsed_us: u128,
    pub write_elapsed_us: u128,
    pub commit_elapsed_us: u128,
    pub source_assemblies: u64,
    pub source_assembly_elapsed_us: u128,
    pub prepared_expansions: u64,
    pub prepared_expansion_elapsed_us: u128,
    /// Submitted bounded writer calls, including pre-dispatch rejection.
    /// Actual backend starts/errors/rollbacks remain the independent counters above.
    pub collection_statements: u64,
    pub dictionary_statements: u64,
    pub collection_rows: u64,
    pub collection_max_rows: usize,
    pub collection_max_binds: usize,
    pub collection_max_payload: usize,
    pub collection_oversize_singles: u64,
    pub statistics_batches: u64,
    pub statistics_max_batch_rows: usize,
    pub statistics_max_billing_bytes: usize,
    /// Counts forbidden saved-body/JSON projections without retaining SQL or binds.
    pub request_json_read_statements: u64,
}

#[derive(Clone, Default)]
pub struct DatabaseMeasurement(Arc<Mutex<DatabaseMeasurementSnapshot>>);
impl DatabaseMeasurement {
    pub fn snapshot(&self) -> DatabaseMeasurementSnapshot {
        self.0.lock().unwrap().clone()
    }
    pub fn reset(&self) {
        *self.0.lock().unwrap() = DatabaseMeasurementSnapshot::default();
    }
    pub(super) fn instrumentation(&self) -> impl Instrumentation + use<> {
        let measurement = self.clone();
        let mut started = None;
        let mut kind = 0;
        move |event: InstrumentationEvent<'_>| {
            let mut value = measurement.0.lock().unwrap();
            match event {
                InstrumentationEvent::StartQuery { query, .. } => {
                    value.queries += 1;
                    // Inspect only the statement prefix; never persist its binds.
                    let mut sql = String::new();
                    if std::fmt::write(&mut sql, format_args!("{query}")).is_err() {
                        value.query_format_errors += 1;
                        kind = 0;
                        started = Some(Instant::now());
                        return;
                    }
                    let prefix = sql.trim_start();
                    let cte_write = prefix.starts_with("WITH")
                        && prefix
                            .split("-- binds")
                            .next()
                            .unwrap_or(prefix)
                            .contains(" INSERT INTO ");
                    if cte_write {
                        value.writes += 1;
                        kind = 2;
                    } else if prefix.starts_with("SELECT") || prefix.starts_with("WITH") {
                        value.reads += 1;
                        let statement = prefix
                            .split("-- binds")
                            .next()
                            .unwrap_or(prefix)
                            .to_ascii_lowercase();
                        if [
                            "detail_json",
                            "billing_json",
                            "diagnostic_json",
                            "json_extract(",
                            "jsonb_",
                            "json_each(",
                            "row_to_json(",
                            "d.*",
                            "t.*",
                        ]
                        .iter()
                        .any(|term| statement.contains(term))
                        {
                            value.request_json_read_statements += 1;
                        }
                        kind = 1;
                    } else if prefix.starts_with("INSERT")
                        || prefix.starts_with("UPDATE")
                        || prefix.starts_with("DELETE")
                    {
                        value.writes += 1;
                        kind = 2;
                    } else if prefix.starts_with("BEGIN")
                        || prefix.starts_with("COMMIT")
                        || prefix.starts_with("ROLLBACK")
                    {
                        value.transaction_statements += 1;
                        kind = if prefix.starts_with("COMMIT") { 3 } else { 0 };
                    } else {
                        kind = 0;
                    }
                    started = Some(Instant::now());
                }
                InstrumentationEvent::FinishQuery { error, .. } => {
                    if let Some(at) = started.take() {
                        let elapsed = at.elapsed().as_micros();
                        value.query_elapsed_us += elapsed;
                        match kind {
                            1 => value.read_elapsed_us += elapsed,
                            2 => value.write_elapsed_us += elapsed,
                            3 => value.commit_elapsed_us += elapsed,
                            _ => {}
                        }
                    }
                    value.query_errors += u64::from(error.is_some());
                }
                InstrumentationEvent::CacheQuery { .. } => value.cache_preparations += 1,
                InstrumentationEvent::BeginTransaction { .. } => value.transaction_begins += 1,
                InstrumentationEvent::CommitTransaction { .. } => value.transaction_commits += 1,
                InstrumentationEvent::RollbackTransaction { .. } => {
                    value.transaction_rollbacks += 1
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::DebugQuery;
    use std::fmt;

    #[derive(Debug)]
    struct FormattingFailure;
    impl fmt::Display for FormattingFailure {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            Err(fmt::Error)
        }
    }
    impl DebugQuery for FormattingFailure {}

    #[test]
    fn query_format_failure_preserves_measurement_and_later_events() {
        let measurement = DatabaseMeasurement::default();
        let mut instrumentation = measurement.instrumentation();
        let failed = FormattingFailure;
        instrumentation.on_connection_event(InstrumentationEvent::start_query(&failed));
        let rejected = diesel::result::Error::QueryBuilderError(Box::new(fmt::Error));
        instrumentation
            .on_connection_event(InstrumentationEvent::finish_query(&failed, Some(&rejected)));
        // Formatting can fail after Diesel has already built a valid query;
        // that execution may still succeed and must remain observable.
        instrumentation.on_connection_event(InstrumentationEvent::start_query(&failed));
        instrumentation.on_connection_event(InstrumentationEvent::finish_query(&failed, None));
        let next = diesel::connection::StrQueryHelper::new("INSERT INTO fixture VALUES(1)");
        instrumentation.on_connection_event(InstrumentationEvent::start_query(&next));
        instrumentation.on_connection_event(InstrumentationEvent::finish_query(&next, None));
        let snapshot = measurement.snapshot();
        assert_eq!(snapshot.queries, 3);
        assert_eq!(snapshot.query_errors, 1);
        assert_eq!(snapshot.query_format_errors, 2);
        assert_eq!(snapshot.reads, 0);
        assert_eq!(snapshot.writes, 1);
        measurement.reset();
        assert_eq!(measurement.snapshot().query_format_errors, 0);
    }
}

tokio::task_local! { pub(super) static TEST_MEASUREMENT: Option<DatabaseMeasurement>; }

pub(crate) fn measure_collection(rows: usize, binds: usize, payload: usize, dictionary: bool) {
    TEST_MEASUREMENT
        .try_with(|measurement| {
            if let Some(measurement) = measurement {
                let mut value = measurement.0.lock().unwrap();
                value.collection_statements += 1;
                value.dictionary_statements += u64::from(dictionary);
                value.collection_rows += rows as u64;
                value.collection_max_rows = value.collection_max_rows.max(rows);
                value.collection_max_binds = value.collection_max_binds.max(binds);
                value.collection_max_payload = value.collection_max_payload.max(payload);
                value.collection_oversize_singles += u64::from(payload > 256 * 1024 && rows == 1);
            }
        })
        .ok();
}

pub(crate) fn measure_statistics_batch(rows: usize, billing_bytes: usize) {
    TEST_MEASUREMENT
        .try_with(|measurement| {
            if let Some(measurement) = measurement {
                let mut value = measurement.0.lock().unwrap();
                value.statistics_batches += 1;
                value.statistics_max_batch_rows = value.statistics_max_batch_rows.max(rows);
                value.statistics_max_billing_bytes =
                    value.statistics_max_billing_bytes.max(billing_bytes);
            }
        })
        .ok();
}

pub(crate) struct PhaseMeasurement {
    measurement: Option<DatabaseMeasurement>,
    started: Instant,
    expansion: bool,
}
impl Drop for PhaseMeasurement {
    fn drop(&mut self) {
        if let Some(measurement) = &self.measurement {
            let mut value = measurement.0.lock().unwrap();
            if self.expansion {
                value.prepared_expansion_elapsed_us += self.started.elapsed().as_micros();
            } else {
                value.source_assembly_elapsed_us += self.started.elapsed().as_micros();
            }
        }
    }
}
fn phase(expansion: bool) -> PhaseMeasurement {
    let measurement = TEST_MEASUREMENT.try_with(Clone::clone).ok().flatten();
    if let Some(measurement) = &measurement {
        let mut value = measurement.0.lock().unwrap();
        if expansion {
            value.prepared_expansions += 1;
        } else {
            value.source_assemblies += 1;
        }
    }
    PhaseMeasurement {
        measurement,
        started: Instant::now(),
        expansion,
    }
}
pub(crate) fn measure_source_assembly() -> PhaseMeasurement {
    phase(false)
}
pub(crate) fn measure_prepared_expansion() -> PhaseMeasurement {
    phase(true)
}

impl DatabaseRuntime {
    /// Applies to subsequently accepted operations; already accepted owners
    /// retain their measurement through completion.
    pub fn set_test_measurement(&self, measurement: Option<DatabaseMeasurement>) {
        *self.inner.test_measurement.lock().unwrap() = measurement;
    }
}

pub(super) fn instrument(
    connection: &mut RuntimeConnection,
    measurement: &Option<DatabaseMeasurement>,
) {
    match connection {
        RuntimeConnection::Postgres(connection) => {
            if let Some(measurement) = measurement {
                connection.set_instrumentation(measurement.instrumentation());
            } else {
                connection.set_instrumentation(|_: InstrumentationEvent<'_>| {});
            }
        }
        RuntimeConnection::Sqlite(connection) => {
            if let Some(measurement) = measurement {
                connection.set_instrumentation(measurement.instrumentation());
            } else {
                connection.set_instrumentation(|_: InstrumentationEvent<'_>| {});
            }
        }
    }
}
