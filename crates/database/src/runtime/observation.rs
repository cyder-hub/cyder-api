//! Scoped production timings. Only counts and monotonic clocks touch Diesel
//! instrumentation; opaque queries, bindings, results and error text are ignored.
use super::{
    DatabaseBackendKind, DatabaseRuntime, DatabaseRuntimeInner, DatabaseWorkload, RuntimeConnection,
};
use diesel::connection::{Instrumentation, InstrumentationEvent};
use diesel_async::AsyncConnection;
use std::{
    future::Future,
    panic::AssertUnwindSafe,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseObservationOutcome {
    Success,
    Failure,
    Timeout,
    Busy,
    Rejected,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseObservationPhase {
    Admission,
    Decode,
    Aggregate,
    Sort,
    Serialize,
    SourceAssembly,
}
impl DatabaseObservationPhase {
    const fn index(self) -> usize {
        self as usize
    }
}
pub const OBSERVATION_PHASE_COUNT: usize = 6;

#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct DatabasePhaseTiming {
    pub duration_us: u64,
    pub count: u64,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct DatabaseObservationSnapshot {
    pub operations: u64,
    pub pending_operations: u64,
    pub queue_us: u64,
    pub connection_us: u64,
    pub operation_us: u64,
    pub sql_count: u64,
    /// Sum of per-operation SQL active intervals. Concurrent phases may overlap;
    /// this is driver-observed elapsed time, not database CPU or scan time.
    pub sql_us: u64,
    pub sql_errors: u64,
    pub max_sql_us: Option<u64>,
    pub overlapping_sql: bool,
    pub transaction_begins: u64,
    pub transaction_commits: u64,
    pub transaction_rollbacks: u64,
    pub counter_saturated: bool,
    pub phases: [DatabasePhaseTiming; OBSERVATION_PHASE_COUNT],
}

#[derive(Clone, Debug)]
pub struct DatabaseOperationObservation {
    pub correlation_id: Uuid,
    pub operation_id: u64,
    pub backend: DatabaseBackendKind,
    pub workload: DatabaseWorkload,
    pub outcome: DatabaseObservationOutcome,
    pub caller_finished: bool,
    pub queue_us: u64,
    pub connection_us: u64,
    pub total_us: u64,
    pub sql: DatabaseObservationSnapshot,
}

/// Callbacks must be bounded and non-blocking. An observer panic is isolated
/// from the business result and cannot turn a successful commit into a retry.
pub trait DatabaseObservationSink: Send + Sync {
    fn completed(&self, event: DatabaseOperationObservation);
}

struct ScopeInner {
    owner: Weak<DatabaseRuntimeInner>,
    correlation_id: Uuid,
    sink: Arc<dyn DatabaseObservationSink>,
    snapshot: Mutex<DatabaseObservationSnapshot>,
    caller_finished: AtomicBool,
    sequence: AtomicU64,
}

#[derive(Clone)]
pub struct DatabaseObservationScope(Arc<ScopeInner>);
impl DatabaseObservationScope {
    pub fn new(
        runtime: &DatabaseRuntime,
        correlation_id: Uuid,
        sink: Arc<dyn DatabaseObservationSink>,
    ) -> Self {
        Self(Arc::new(ScopeInner {
            owner: Arc::downgrade(&runtime.inner),
            correlation_id,
            sink,
            snapshot: Mutex::new(Default::default()),
            caller_finished: AtomicBool::new(false),
            sequence: AtomicU64::new(0),
        }))
    }
    pub fn current() -> Option<Self> {
        OBSERVATION_SCOPE.try_with(Clone::clone).ok().flatten()
    }
    pub async fn run<F: Future>(&self, future: F) -> F::Output {
        OBSERVATION_SCOPE.scope(Some(self.clone()), future).await
    }
    pub async fn propagate<F: Future>(captured: Option<Self>, future: F) -> F::Output {
        OBSERVATION_SCOPE.scope(captured, future).await
    }
    pub fn snapshot(&self) -> DatabaseObservationSnapshot {
        self.0.snapshot.lock().unwrap().clone()
    }
    pub fn finish_caller(&self) -> DatabaseObservationSnapshot {
        self.0.caller_finished.store(true, Ordering::Release);
        self.snapshot()
    }
    pub fn phase(phase: DatabaseObservationPhase) -> DatabasePhaseGuard {
        let scope = Self::current();
        DatabasePhaseGuard {
            started: scope.as_ref().map(|_| Instant::now()),
            scope,
            phase,
        }
    }
    fn for_runtime(runtime: &DatabaseRuntime) -> Option<Self> {
        Self::current()
            .filter(|scope| Weak::ptr_eq(&scope.0.owner, &Arc::downgrade(&runtime.inner)))
    }
}

tokio::task_local! { static OBSERVATION_SCOPE: Option<DatabaseObservationScope>; }

pub struct DatabasePhaseGuard {
    scope: Option<DatabaseObservationScope>,
    phase: DatabaseObservationPhase,
    started: Option<Instant>,
}
impl Drop for DatabasePhaseGuard {
    fn drop(&mut self) {
        if let (Some(scope), Some(started)) = (&self.scope, self.started) {
            let mut snapshot = scope.0.snapshot.lock().unwrap();
            let timing = &mut snapshot.phases[self.phase.index()];
            timing.duration_us = timing.duration_us.saturating_add(micros(started));
            timing.count = timing.count.saturating_add(1);
        }
    }
}

fn micros(at: Instant) -> u64 {
    u64::try_from(at.elapsed().as_micros()).unwrap_or(u64::MAX)
}
fn add(target: &mut u64, value: u64) -> bool {
    let (sum, overflow) = target.overflowing_add(value);
    *target = if overflow { u64::MAX } else { sum };
    overflow
}

pub(super) struct DatabaseOperationTiming {
    scope: Option<DatabaseObservationScope>,
    backend: DatabaseBackendKind,
    workload: DatabaseWorkload,
    started: Option<Instant>,
    phase_started: Option<Instant>,
    queue_us: u64,
    connection_us: u64,
    sql: Option<Arc<Mutex<DatabaseObservationSnapshot>>>,
    operation_id: u64,
    completed: bool,
    admission_done: bool,
}

impl DatabaseOperationTiming {
    pub(super) fn start(runtime: &DatabaseRuntime, workload: DatabaseWorkload) -> Self {
        let scope = DatabaseObservationScope::for_runtime(runtime);
        let operation_id = scope.as_ref().map_or(0, |scope| {
            let mut snapshot = scope.0.snapshot.lock().unwrap();
            snapshot.pending_operations = snapshot.pending_operations.saturating_add(1);
            scope.0.sequence.fetch_add(1, Ordering::Relaxed)
        });
        let started = scope.as_ref().map(|_| Instant::now());
        let sql = scope
            .as_ref()
            .map(|_| Arc::new(Mutex::new(Default::default())));
        Self {
            scope,
            backend: runtime.backend(),
            workload,
            started,
            phase_started: started,
            queue_us: 0,
            connection_us: 0,
            sql,
            operation_id,
            completed: false,
            admission_done: false,
        }
    }
    pub(super) fn admitted(&mut self) {
        self.admission_done = true;
        if let Some(started) = self.phase_started {
            self.queue_us = micros(started);
            self.phase_started = Some(Instant::now());
        }
    }
    pub(super) fn acquired(&mut self) {
        if let Some(started) = self.phase_started {
            self.connection_us = micros(started);
            self.phase_started = None;
        }
    }
    pub(super) fn scope(&self) -> Option<DatabaseObservationScope> {
        self.scope.clone()
    }
    pub(super) fn install(
        &self,
        connection: &mut RuntimeConnection,
        #[cfg(any(test, feature = "test-support"))] measurement: &Option<
            super::measurement::DatabaseMeasurement,
        >,
    ) {
        let Some(sql) = &self.sql else {
            return;
        };
        let instrumentation = SqlTimings {
            snapshot: Arc::clone(sql),
            active: 0,
            started: None,
        };
        #[cfg(any(test, feature = "test-support"))]
        if let Some(measurement) = measurement {
            set_instrumentation(
                connection,
                CombinedInstrumentation {
                    production: instrumentation,
                    testing: measurement.instrumentation(),
                },
            );
            return;
        }
        set_instrumentation(connection, instrumentation);
    }
    pub(super) fn finish(&mut self, outcome: DatabaseObservationOutcome) {
        if self.completed {
            return;
        }
        self.completed = true;
        let Some(scope) = &self.scope else {
            return;
        };
        if let Some(started) = self.phase_started.take() {
            if self.admission_done {
                self.connection_us = micros(started);
            } else {
                self.queue_us = micros(started);
            }
        }
        let total_us = self.started.map_or(0, micros);
        let sql = self.sql.as_ref().unwrap().lock().unwrap().clone();
        {
            let mut snapshot = scope.0.snapshot.lock().unwrap();
            snapshot.pending_operations = snapshot.pending_operations.saturating_sub(1);
            let saturated = add(&mut snapshot.operations, 1);
            snapshot.counter_saturated |= saturated;
            snapshot.queue_us = snapshot.queue_us.saturating_add(self.queue_us);
            snapshot.connection_us = snapshot.connection_us.saturating_add(self.connection_us);
            snapshot.operation_us = snapshot.operation_us.saturating_add(total_us);
            snapshot.sql_count = snapshot.sql_count.saturating_add(sql.sql_count);
            snapshot.sql_us = snapshot.sql_us.saturating_add(sql.sql_us);
            snapshot.sql_errors = snapshot.sql_errors.saturating_add(sql.sql_errors);
            snapshot.transaction_begins = snapshot
                .transaction_begins
                .saturating_add(sql.transaction_begins);
            snapshot.transaction_commits = snapshot
                .transaction_commits
                .saturating_add(sql.transaction_commits);
            snapshot.transaction_rollbacks = snapshot
                .transaction_rollbacks
                .saturating_add(sql.transaction_rollbacks);
            snapshot.overlapping_sql |= sql.overlapping_sql;
            snapshot.counter_saturated |= sql.counter_saturated;
            if !snapshot.overlapping_sql {
                snapshot.max_sql_us = snapshot.max_sql_us.max(sql.max_sql_us);
            } else {
                snapshot.max_sql_us = None;
            }
        }
        let event = DatabaseOperationObservation {
            correlation_id: scope.0.correlation_id,
            operation_id: self.operation_id,
            backend: self.backend,
            workload: self.workload,
            outcome,
            caller_finished: scope.0.caller_finished.load(Ordering::Acquire),
            queue_us: self.queue_us,
            connection_us: self.connection_us,
            total_us,
            sql,
        };
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| scope.0.sink.completed(event)));
    }
}
impl Drop for DatabaseOperationTiming {
    fn drop(&mut self) {
        self.finish(DatabaseObservationOutcome::Cancelled);
    }
}

struct SqlTimings {
    snapshot: Arc<Mutex<DatabaseObservationSnapshot>>,
    active: u32,
    started: Option<Instant>,
}
impl Instrumentation for SqlTimings {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        self.observe(&event);
    }
}
impl SqlTimings {
    fn observe(&mut self, event: &InstrumentationEvent<'_>) {
        let mut snapshot = self.snapshot.lock().unwrap();
        match event {
            InstrumentationEvent::StartQuery { .. } => {
                let saturated = add(&mut snapshot.sql_count, 1);
                snapshot.counter_saturated |= saturated;
                if self.active == 0 {
                    self.started = Some(Instant::now());
                } else {
                    snapshot.overlapping_sql = true;
                    snapshot.max_sql_us = None;
                }
                self.active = self.active.saturating_add(1);
            }
            InstrumentationEvent::FinishQuery { error, .. } => {
                snapshot.sql_errors = snapshot
                    .sql_errors
                    .saturating_add(u64::from(error.is_some()));
                self.active = self.active.saturating_sub(1);
                if self.active == 0
                    && let Some(started) = self.started.take()
                {
                    let us = micros(started);
                    snapshot.sql_us = snapshot.sql_us.saturating_add(us);
                    if !snapshot.overlapping_sql {
                        snapshot.max_sql_us = snapshot.max_sql_us.max(Some(us));
                    }
                }
            }
            InstrumentationEvent::BeginTransaction { .. } => {
                snapshot.transaction_begins = snapshot.transaction_begins.saturating_add(1)
            }
            InstrumentationEvent::CommitTransaction { .. } => {
                snapshot.transaction_commits = snapshot.transaction_commits.saturating_add(1)
            }
            InstrumentationEvent::RollbackTransaction { .. } => {
                snapshot.transaction_rollbacks = snapshot.transaction_rollbacks.saturating_add(1)
            }
            _ => {}
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
struct CombinedInstrumentation<T: Instrumentation> {
    production: SqlTimings,
    testing: T,
}
#[cfg(any(test, feature = "test-support"))]
impl<T: Instrumentation> Instrumentation for CombinedInstrumentation<T> {
    fn on_connection_event(&mut self, event: InstrumentationEvent<'_>) {
        self.production.observe(&event);
        self.testing.on_connection_event(event);
    }
}

fn set_instrumentation(
    connection: &mut RuntimeConnection,
    instrumentation: impl Instrumentation + Send + 'static,
) {
    match connection {
        RuntimeConnection::Postgres(connection) => connection.set_instrumentation(instrumentation),
        RuntimeConnection::Sqlite(connection) => connection.set_instrumentation(instrumentation),
    }
}
pub(super) fn clear(connection: &mut RuntimeConnection) {
    set_instrumentation(connection, |_: InstrumentationEvent<'_>| {});
}

#[cfg(test)]
mod tests;
