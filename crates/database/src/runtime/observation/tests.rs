use super::*;
use crate::{TestDatabase, error::PersistenceError, runtime::db_execute};
use diesel::connection::{DebugQuery, StrQueryHelper};
use std::fmt;

#[derive(Default)]
struct Capture(Mutex<Vec<DatabaseOperationObservation>>);
impl DatabaseObservationSink for Capture {
    fn completed(&self, event: DatabaseOperationObservation) {
        self.0.lock().unwrap().push(event);
    }
}

struct ForbiddenFormat;
impl fmt::Debug for ForbiddenFormat {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        panic!("opaque SQL must never be formatted");
    }
}
impl fmt::Display for ForbiddenFormat {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        panic!("SQL/binds must never be formatted");
    }
}
impl DebugQuery for ForbiddenFormat {}
impl std::error::Error for ForbiddenFormat {}

#[test]
fn production_events_never_format_opaque_query_or_error() {
    let snapshot = Arc::new(Mutex::new(Default::default()));
    let mut instrumentation = SqlTimings {
        snapshot: snapshot.clone(),
        active: 0,
        started: None,
    };
    let opaque = ForbiddenFormat;
    instrumentation.on_connection_event(InstrumentationEvent::start_query(&opaque));
    let error = diesel::result::Error::QueryBuilderError(Box::new(ForbiddenFormat));
    instrumentation.on_connection_event(InstrumentationEvent::finish_query(&opaque, Some(&error)));
    let snapshot = snapshot.lock().unwrap();
    assert_eq!(snapshot.sql_count, 1);
    assert_eq!(snapshot.sql_errors, 1);
}

#[test]
fn overlap_is_explicit_and_does_not_invent_individual_query_durations() {
    let snapshot = Arc::new(Mutex::new(Default::default()));
    let mut instrumentation = SqlTimings {
        snapshot: snapshot.clone(),
        active: 0,
        started: None,
    };
    let query = StrQueryHelper::new("not inspected");
    for _ in 0..2 {
        instrumentation.on_connection_event(InstrumentationEvent::start_query(&query));
    }
    for _ in 0..2 {
        instrumentation.on_connection_event(InstrumentationEvent::finish_query(&query, None));
    }
    let snapshot = snapshot.lock().unwrap();
    assert_eq!(snapshot.sql_count, 2);
    assert!(snapshot.overlapping_sql);
    assert!(snapshot.max_sql_us.is_none());
}

async fn two_queries(runtime: &DatabaseRuntime) {
    runtime
        .run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("SELECT 1"), &mut **conn)
                        .await
                        .map_err(PersistenceError::from)?;
                    diesel_async::RunQueryDsl::execute(diesel::sql_query("SELECT 2"), &mut **conn)
                        .await
                        .map_err(PersistenceError::from)?;
                    Ok(())
                })
            })
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn sqlite_scoped_counts_do_not_include_next_checkout_or_another_instance() {
    let first = TestDatabase::new_sqlite_default("observed-first.sqlite").await;
    let second = TestDatabase::new_sqlite_default("observed-second.sqlite").await;
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&first.runtime(), Uuid::new_v4(), capture.clone());
    scope
        .run(async {
            two_queries(&first.runtime()).await;
            two_queries(&second.runtime()).await;
        })
        .await;
    assert_eq!(scope.finish_caller().sql_count, 2);
    assert_eq!(capture.0.lock().unwrap().len(), 1);
    two_queries(&first.runtime()).await;
    assert_eq!(
        capture.0.lock().unwrap().len(),
        1,
        "no context leaks through the connection pool"
    );
    first.runtime().close_and_drain().await;
    second.runtime().close_and_drain().await;
}

#[tokio::test]
async fn caller_end_does_not_lose_the_accepted_backend_completion() {
    let database = TestDatabase::new_sqlite_default("observed-after-caller.sqlite").await;
    let runtime = database.runtime();
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&runtime, Uuid::new_v4(), capture.clone());
    let (entered, wait) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let owned = scope.clone();
    let caller = tokio::spawn(async move {
        owned
            .run(
                runtime.run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        entered.send(()).unwrap();
                        released.await.unwrap();
                        Ok(())
                    })
                }),
            )
            .await
    });
    wait.await.unwrap();
    assert_eq!(scope.finish_caller().pending_operations, 1);
    caller.abort();
    let _ = caller.await;
    release.send(()).unwrap();
    database.runtime().close_and_drain().await;
    let records = capture.0.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].caller_finished);
    assert_eq!(records[0].outcome, DatabaseObservationOutcome::Success);
    assert_eq!(scope.snapshot().pending_operations, 0);
}

async fn parallel_scopes(runtime: &DatabaseRuntime) {
    let capture = Arc::new(Capture::default());
    let first = DatabaseObservationScope::new(runtime, Uuid::new_v4(), capture.clone());
    let second = DatabaseObservationScope::new(runtime, Uuid::new_v4(), capture.clone());
    tokio::join!(
        first.run(two_queries(runtime)),
        second.run(two_queries(runtime))
    );
    assert_eq!(first.finish_caller().sql_count, 2);
    assert_eq!(second.finish_caller().sql_count, 2);
    let records = capture.0.lock().unwrap();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0].correlation_id, records[1].correlation_id);
    assert!(
        records.iter().all(|record| record.sql.sql_count == 2
            && record.outcome == DatabaseObservationOutcome::Success)
    );
}

#[tokio::test]
async fn sqlite_parallel_scopes_and_disabled_measurement_are_isolated() {
    let database = TestDatabase::new_sqlite_default("observed-parallel.sqlite").await;
    let runtime = database.runtime();
    let disabled = DatabaseOperationTiming::start(&runtime, DatabaseWorkload::Foreground);
    assert!(disabled.started.is_none() && disabled.sql.is_none());
    drop(disabled);
    parallel_scopes(&runtime).await;
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_actual_failure_keeps_fixed_outcome_without_sql_or_error_text() {
    let database = TestDatabase::new_sqlite_default("observed-failure.sqlite").await;
    let runtime = database.runtime();
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&runtime, Uuid::new_v4(), capture.clone());
    let result: Result<(), PersistenceError> = scope
        .run(runtime.run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("SELECT * FROM PRIVATE_OBSERVATION_CANARY_MISSING"),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    Ok(())
                })
            })
        }))
        .await;
    assert!(result.is_err());
    let records = capture.0.lock().unwrap();
    assert_eq!(records[0].outcome, DatabaseObservationOutcome::Failure);
    assert_eq!(records[0].sql.sql_count, 1);
    assert_eq!(records[0].sql.sql_errors, 1);
    assert!(!format!("{records:?}").contains("PRIVATE_OBSERVATION_CANARY"));
    drop(records);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn elapsed_runtime_deadline_and_closed_admission_keep_real_outcomes() {
    let database = TestDatabase::new_sqlite(
        "observed-deadline.sqlite",
        1,
        crate::DatabaseIoConfig {
            operation_deadline_seconds: 1,
            sqlite_busy_timeout_seconds: 1,
            ..Default::default()
        },
    )
    .await;
    let runtime = database.runtime();
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&runtime, Uuid::new_v4(), capture.clone());
    let (entered, wait) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let owned = scope.clone();
    let backend = runtime.clone();
    tokio::time::pause();
    let caller = tokio::spawn(async move {
        owned
            .run(
                backend.run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        entered.send(()).unwrap();
                        released.await.unwrap();
                        Ok(())
                    })
                }),
            )
            .await
    });
    wait.await.unwrap();
    tokio::time::advance(std::time::Duration::from_secs(2)).await;
    while runtime.snapshot().operation_deadline_exceeded == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(scope.snapshot().pending_operations, 1);
    release.send(()).unwrap();
    assert!(matches!(
        caller.await.unwrap(),
        Err(PersistenceError::OperationDeadlineExceeded { .. })
    ));
    assert_eq!(
        capture.0.lock().unwrap()[0].outcome,
        DatabaseObservationOutcome::Timeout
    );
    assert_eq!(scope.finish_caller().pending_operations, 0);
    runtime.close_and_drain().await;
    let closed = DatabaseObservationScope::new(&runtime, Uuid::new_v4(), capture.clone());
    assert!(matches!(
        closed
            .run(
                runtime.run_test_operation(DatabaseWorkload::Foreground, || Box::pin(async {
                    Ok(())
                }))
            )
            .await,
        Err(PersistenceError::ShuttingDown)
    ));
    assert_eq!(
        capture.0.lock().unwrap()[1].outcome,
        DatabaseObservationOutcome::Rejected
    );
}

#[tokio::test]
#[ignore = "requires guarded loopback PostgreSQL 17 cyder_facts_observation_test"]
async fn postgres17_real_sql_parallel_scope_and_connection_reuse() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_facts_observation_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    parallel_scopes(&database.runtime()).await;
    let capture = Arc::new(Capture::default());
    let scope = DatabaseObservationScope::new(&database.runtime(), Uuid::new_v4(), capture.clone());
    scope.run(two_queries(&database.runtime())).await;
    assert_eq!(scope.finish_caller().sql_count, 2);
    two_queries(&database.runtime()).await;
    assert_eq!(capture.0.lock().unwrap().len(), 1);
    database.runtime().close_and_drain().await;
}
