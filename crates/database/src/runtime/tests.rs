use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use diesel::{
    Connection, QueryableByName, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Integer},
};
use diesel_async::{AsyncConnection, SimpleAsyncConnection};
use tokio::sync::Notify;

use crate::DatabaseIoConfig;
use crate::test_support::TestDatabase;

use super::*;

#[derive(QueryableByName)]
struct CountValue {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[tokio::test]
async fn sqlite_write_admission_keeps_reads_available_and_survives_caller_cancellation() {
    let database = TestDatabase::new_sqlite_default("write-admission-owner.sqlite").await;
    let runtime = database.runtime();
    let (entered, started) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let owner = Arc::clone(&runtime);
    let first = tokio::spawn(async move {
        owner
            .run_write_domain_error::<_, PersistenceError, _>(
                DatabaseWorkload::Foreground,
                move |_| {
                    Box::pin(async move {
                        entered.send(()).unwrap();
                        released.await.unwrap();
                        Ok(())
                    })
                },
            )
            .await
    });
    started.await.unwrap();
    first.abort();
    let _ = first.await;
    let (entered, mut started) = tokio::sync::oneshot::channel();
    let owner = Arc::clone(&runtime);
    let second = tokio::spawn(async move {
        owner
            .run_write_domain_error::<_, PersistenceError, _>(
                DatabaseWorkload::Foreground,
                move |_| {
                    Box::pin(async move {
                        entered.send(()).unwrap();
                        Ok(())
                    })
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while runtime.snapshot().waiting == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        started.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    // Waiting writers consume neither a pool connection nor a reader slot.
    tokio::time::timeout(Duration::from_secs(1), runtime.readiness_probe())
        .await
        .unwrap()
        .unwrap();
    release.send(()).unwrap();
    started.await.unwrap();
    second.await.unwrap().unwrap();
    assert!(runtime.close_and_drain().await.completed);
}

#[derive(QueryableByName)]
struct SynchronousMode {
    #[diesel(sql_type = Integer)]
    synchronous: i32,
}

#[tokio::test]
async fn foreground_and_background_sqlite_operations_preserve_full_durability() {
    let database = TestDatabase::new_sqlite_default("runtime-projection-sync.sqlite").await;
    let runtime = database.runtime();
    let durable = runtime
        .run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<SynchronousMode>(
                        diesel::sql_query("PRAGMA synchronous"),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.synchronous)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap();
    let projection = runtime
        .run_db(DatabaseWorkload::Background, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<SynchronousMode>(
                        diesel::sql_query("PRAGMA synchronous"),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.synchronous)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(durable, 2);
    assert_eq!(projection, 2);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn in_memory_sqlite_background_uses_the_same_database() {
    let runtime = DatabaseRuntime::connect(
        ":memory:",
        1,
        DatabaseIoConfig::default(),
        Arc::clone(crate::test_support::test_id_generator()),
    )
    .await
    .unwrap();
    runtime
        .run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("CREATE TABLE projection_probe(value BIGINT NOT NULL)"),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap();
    let table_count = runtime
        .run_db(DatabaseWorkload::Background, |connection| {
            Box::pin(async move {
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountValue>(
                        diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_master WHERE name='projection_probe'"),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.value)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap();
    assert_eq!(table_count, 1);
    runtime.close_and_drain().await;
}

#[derive(QueryableByName)]
struct TimeoutSettingsRow {
    #[diesel(sql_type = BigInt)]
    statement_timeout_ms: i64,
    #[diesel(sql_type = BigInt)]
    idle_transaction_timeout_ms: i64,
}

#[derive(Clone)]
struct BlockingSqliteFunction {
    started: Arc<AtomicBool>,
    release: Arc<(Mutex<bool>, Condvar)>,
}

impl BlockingSqliteFunction {
    fn new() -> Self {
        Self {
            started: Arc::new(AtomicBool::new(false)),
            release: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }

    async fn wait_until_started(&self) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while !self.started.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("blocking SQLite function should start");
    }

    fn release(&self) {
        let (released, condition) = &*self.release;
        *released.lock().expect("release lock should not poison") = true;
        condition.notify_all();
    }
}

async fn register_blocking_sqlite_function(
    connection: &mut RuntimeConnection,
    function_name: &'static str,
    function: BlockingSqliteFunction,
    workload: DatabaseWorkload,
) -> Result<(), PersistenceError> {
    let RuntimeConnection::Sqlite(connection) = connection else {
        panic!("blocking SQLite function requires a SQLite runtime");
    };
    let started = Arc::clone(&function.started);
    let release = Arc::clone(&function.release);
    connection
        .spawn_blocking(move |connection| {
            connection.register_noarg_sql_function::<BigInt, i64, _>(
                function_name,
                false,
                move || {
                    started.store(true, Ordering::Release);
                    let (released, condition) = &*release;
                    let mut released = released.lock().expect("release lock should not poison");
                    while !*released {
                        released = condition
                            .wait(released)
                            .expect("release lock should not poison while waiting");
                    }
                    1
                },
            )
        })
        .await
        .map_err(|_| PersistenceError::execution(DatabaseBackendKind::Sqlite, workload))
}

fn runtime_config(max_waiters: u32) -> DatabaseIoConfig {
    DatabaseIoConfig {
        max_waiters,
        queue_wait_timeout_seconds: 1,
        operation_deadline_seconds: 3,
        sqlite_busy_timeout_seconds: 1,
    }
}

fn postgres_execution_error() -> PersistenceError {
    PersistenceError::execution(DatabaseBackendKind::Postgres, DatabaseWorkload::Foreground)
}

async fn run_postgres_batch(
    runtime: &DatabaseRuntime,
    statement: &'static str,
) -> Result<(), PersistenceError> {
    runtime
        .run(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(connection) = connection else {
                    panic!("PostgreSQL runtime test requires a PostgreSQL runtime");
                };
                connection
                    .batch_execute(statement)
                    .await
                    .map_err(|_| postgres_execution_error())
            })
        })
        .await
}

async fn postgres_count(runtime: &DatabaseRuntime, query: &'static str) -> i64 {
    runtime
        .run(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(connection) = connection else {
                    panic!("PostgreSQL runtime test requires a PostgreSQL runtime");
                };
                diesel_async::RunQueryDsl::get_result::<CountValue>(
                    diesel::sql_query(query),
                    &mut **connection,
                )
                .await
                .map(|row| row.value)
                .map_err(|_| postgres_execution_error())
            })
        })
        .await
        .expect("PostgreSQL runtime count should query")
}

async fn postgres_timeout_settings(runtime: &DatabaseRuntime) -> TimeoutSettingsRow {
    runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(connection) = connection else {
                    panic!("PostgreSQL runtime test requires a PostgreSQL runtime");
                };
                diesel_async::RunQueryDsl::get_result::<TimeoutSettingsRow>(
                    diesel::sql_query(
                        "SELECT \
                        (SELECT setting::bigint FROM pg_settings WHERE name = 'statement_timeout') \
                            AS statement_timeout_ms, \
                        (SELECT setting::bigint FROM pg_settings \
                            WHERE name = 'idle_in_transaction_session_timeout') \
                            AS idle_transaction_timeout_ms",
                    ),
                    &mut **connection,
                )
                .await
                .map_err(|_| postgres_execution_error())
            })
        })
        .await
        .expect("PostgreSQL timeout settings should query")
}

async fn wait_for_snapshot(
    runtime: &DatabaseRuntime,
    predicate: impl Fn(&DatabaseRuntimeSnapshot) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = runtime.snapshot();
            if predicate(&snapshot) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("runtime snapshot condition should become true");
}

#[tokio::test]
async fn sqlite_runtime_reports_file_failure_and_recovers_when_path_is_restored() {
    let temp_dir = tempfile::tempdir().expect("temporary directory should create");
    let non_directory = temp_dir.path().join("not-a-directory");
    std::fs::write(&non_directory, b"block sqlite parent").expect("blocking file should create");
    let database_url = non_directory
        .join("runtime.sqlite")
        .to_string_lossy()
        .into_owned();
    let id_generator = Arc::clone(crate::test_support::test_id_generator());

    let result = DatabaseRuntime::connect(
        &database_url,
        1,
        runtime_config(1),
        Arc::clone(&id_generator),
    )
    .await;
    assert!(matches!(
        result,
        Err(DatabaseRuntimeInitError::Pool {
            backend: DatabaseBackendKind::Sqlite,
        })
    ));

    std::fs::remove_file(&non_directory).expect("blocking path file should remove");
    std::fs::create_dir(&non_directory).expect("database parent directory should create");
    let runtime = DatabaseRuntime::connect(&database_url, 1, runtime_config(1), id_generator)
        .await
        .expect("SQLite runtime should recover after the path is restored");
    runtime
        .readiness_probe()
        .await
        .expect("recovered SQLite runtime should be ready");
    assert!(runtime.snapshot().last_success_at_ms.is_some());
}

fn hold_operation(
    runtime: Arc<DatabaseRuntime>,
    workload: DatabaseWorkload,
    started: Arc<Notify>,
    release: Arc<Notify>,
) -> tokio::task::JoinHandle<Result<(), PersistenceError>> {
    tokio::spawn(async move {
        runtime
            .run(workload, move |_connection| {
                Box::pin(async move {
                    started.notify_one();
                    release.notified().await;
                    Ok(())
                })
            })
            .await
    })
}

#[tokio::test]
async fn sqlite_runtime_executes_queries_and_transactions_with_one_connection() {
    let database = TestDatabase::new_sqlite("runtime-query.sqlite", 2, runtime_config(4)).await;
    let runtime = database.runtime();
    runtime
            .run(DatabaseWorkload::Foreground, |connection| {
                Box::pin(async move {
                    let backend = connection.backend();
                    db_execute!(connection as conn, no_models, {
                        conn.batch_execute(
                            "CREATE TABLE runtime_probe (id BIGINT PRIMARY KEY, value BIGINT NOT NULL);",
                        )
                        .await
                        .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))?;
                    });
                    Ok(())
                })
            })
            .await
            .expect("runtime setup query should succeed");

    runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_transaction!(connection as conn, {
                    conn.batch_execute("INSERT INTO runtime_probe (id, value) VALUES (1, 10);")
                        .await?;
                    Ok::<_, diesel::result::Error>(())
                })
                .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))?;
                Ok(())
            })
        })
        .await
        .expect("runtime transaction should commit");

    let rollback = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_transaction!(connection as conn, {
                    conn.batch_execute("INSERT INTO runtime_probe (id, value) VALUES (2, 20);")
                        .await?;
                    Err::<(), _>(diesel::result::Error::RollbackTransaction)
                })
                .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))?;
                Ok(())
            })
        })
        .await;
    assert!(matches!(rollback, Err(PersistenceError::Execution { .. })));

    let count = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountValue>(
                        diesel::sql_query("SELECT COUNT(*) AS value FROM runtime_probe"),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.value)
                    .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))
                })
            })
        })
        .await
        .expect("runtime count should query");
    assert_eq!(count, 1);
}

#[tokio::test]
async fn admission_rejects_when_max_waiters_is_zero_and_readiness_never_queues() {
    let database =
        TestDatabase::new_sqlite("runtime-no-waiters.sqlite", 1, runtime_config(0)).await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let holder = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&started),
        Arc::clone(&release),
    );
    started.notified().await;

    let rejected = runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async { Ok(()) })
        })
        .await;
    assert_eq!(
        rejected,
        Err(PersistenceError::QueueFull {
            workload: DatabaseWorkload::Foreground,
        })
    );
    assert_eq!(
        runtime.readiness_probe().await,
        Err(PersistenceError::ReadinessUnavailable {
            backend: DatabaseBackendKind::Sqlite,
        })
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.active, 1);
    assert_eq!(snapshot.waiting, 0);
    assert_eq!(snapshot.queue_rejected, 1);

    release.notify_one();
    holder.await.expect("holder task should join").unwrap();
}

#[tokio::test(start_paused = true)]
async fn admission_wait_timeout_updates_telemetry_without_starting_operation() {
    let database =
        TestDatabase::new_sqlite("runtime-wait-timeout.sqlite", 1, runtime_config(1)).await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let holder = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&started),
        Arc::clone(&release),
    );
    started.notified().await;

    let queued_runtime = Arc::clone(&runtime);
    let queued = tokio::spawn(async move {
        queued_runtime
            .run(DatabaseWorkload::Foreground, |_connection| {
                Box::pin(async { Ok(()) })
            })
            .await
    });
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 1).await;
    let rejected = runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async { Ok(()) })
        })
        .await;
    assert_eq!(
        rejected,
        Err(PersistenceError::QueueFull {
            workload: DatabaseWorkload::Foreground,
        })
    );
    let saturated = runtime.snapshot();
    assert_eq!(saturated.active, 1);
    assert_eq!(saturated.waiting, 1);
    assert_eq!(saturated.waiting_foreground, 1);
    assert_eq!(saturated.queue_rejected, 1);

    tokio::time::advance(Duration::from_secs(1)).await;
    let timed_out = queued.await.expect("queued operation should join");
    assert_eq!(
        timed_out,
        Err(PersistenceError::AcquireTimeout {
            workload: DatabaseWorkload::Foreground,
        })
    );
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.active, 1);
    assert_eq!(snapshot.waiting, 0);
    assert_eq!(snapshot.waiting_foreground, 0);
    assert_eq!(snapshot.queue_rejected, 1);
    assert_eq!(snapshot.acquire_timeout, 1);
    assert!(snapshot.last_error_at_ms.is_some());
    assert!(!format!("{snapshot:?}").contains("runtime-wait-timeout.sqlite"));

    release.notify_one();
    holder.await.expect("holder task should join").unwrap();
}

#[tokio::test]
async fn caller_cancellation_while_queued_releases_the_waiter_slot() {
    let database =
        TestDatabase::new_sqlite("runtime-queued-cancel.sqlite", 1, runtime_config(1)).await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let holder = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&started),
        Arc::clone(&release),
    );
    started.notified().await;

    let queued_runtime = Arc::clone(&runtime);
    let queued = tokio::spawn(async move {
        queued_runtime
            .run(DatabaseWorkload::Foreground, |_connection| {
                Box::pin(async { Ok(()) })
            })
            .await
    });
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 1).await;
    queued.abort();
    let _ = queued.await;
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 0).await;
    assert_eq!(runtime.snapshot().active, 1);

    release.notify_one();
    holder.await.unwrap().unwrap();
}

#[tokio::test]
async fn foreground_waiter_starts_before_background_waiter() {
    let database =
        TestDatabase::new_sqlite("runtime-foreground-first.sqlite", 1, runtime_config(4)).await;
    let runtime = database.runtime();
    let holder_started = Arc::new(Notify::new());
    let holder_release = Arc::new(Notify::new());
    let holder = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&holder_started),
        Arc::clone(&holder_release),
    );
    holder_started.notified().await;

    let background_started = Arc::new(Notify::new());
    let background_release = Arc::new(Notify::new());
    let background = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Background,
        Arc::clone(&background_started),
        Arc::clone(&background_release),
    );
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 1).await;

    let foreground_started = Arc::new(Notify::new());
    let foreground_release = Arc::new(Notify::new());
    let foreground = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&foreground_started),
        Arc::clone(&foreground_release),
    );
    wait_for_snapshot(&runtime, |snapshot| {
        snapshot.waiting == 2 && snapshot.waiting_foreground == 1
    })
    .await;

    holder_release.notify_one();
    foreground_started.notified().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), background_started.notified())
            .await
            .is_err(),
        "background operation must not pass a waiting foreground operation"
    );
    foreground_release.notify_one();
    background_started.notified().await;
    background_release.notify_one();

    holder.await.unwrap().unwrap();
    foreground.await.unwrap().unwrap();
    background.await.unwrap().unwrap();
}

#[tokio::test]
async fn background_limit_reserves_capacity_for_foreground() {
    let database =
        TestDatabase::new_sqlite("runtime-background-limit.sqlite", 3, runtime_config(4)).await;
    let runtime = database.runtime();
    let release = Arc::new(Notify::new());
    let mut holders = Vec::new();
    for _ in 0..2 {
        let started = Arc::new(Notify::new());
        holders.push(hold_operation(
            Arc::clone(&runtime),
            DatabaseWorkload::Background,
            Arc::clone(&started),
            Arc::clone(&release),
        ));
        started.notified().await;
    }

    let third_started = Arc::new(Notify::new());
    let third = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Background,
        Arc::clone(&third_started),
        Arc::clone(&release),
    );
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 1).await;

    runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async { Ok(()) })
        })
        .await
        .expect("reserved foreground capacity should remain available");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), third_started.notified())
            .await
            .is_err()
    );

    release.notify_waiters();
    third_started.notified().await;
    release.notify_waiters();
    for holder in holders {
        holder.await.unwrap().unwrap();
    }
    third.await.unwrap().unwrap();
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres_runtime_transactions_timeouts_and_pool_recovery_are_preserved() {
    let mut resource = crate::test_support::fresh::OwnedPostgres::new();
    let database_url = resource.url().to_owned();
    let version = resource
        .database
        .text("SELECT current_setting('server_version_num') AS value");
    assert!(version.starts_with("17"));
    let database = TestDatabase::new_postgres_with_config(
        &database_url,
        2,
        DatabaseIoConfig {
            max_waiters: 0,
            queue_wait_timeout_seconds: 1,
            operation_deadline_seconds: 1,
            sqlite_busy_timeout_seconds: 1,
        },
    )
    .await;
    let runtime = database.runtime();

    run_postgres_batch(
        &runtime,
        "CREATE TABLE r3_22_runtime_probe (id BIGINT PRIMARY KEY, value BIGINT NOT NULL);",
    )
    .await
    .expect("PostgreSQL representative table should create");
    run_postgres_batch(
        &runtime,
        "INSERT INTO r3_22_runtime_probe (id, value) VALUES (1, 10);",
    )
    .await
    .expect("PostgreSQL representative write should commit");
    let rollback = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(connection) = connection else {
                    panic!("PostgreSQL runtime test requires a PostgreSQL runtime");
                };
                connection
                    .transaction::<(), diesel::result::Error, _>(async move |connection| {
                        connection
                            .batch_execute(
                                "INSERT INTO r3_22_runtime_probe (id, value) VALUES (2, 20);",
                            )
                            .await?;
                        Err(diesel::result::Error::RollbackTransaction)
                    })
                    .await
                    .map_err(|_| postgres_execution_error())
            })
        })
        .await;
    assert!(matches!(rollback, Err(PersistenceError::Execution { .. })));
    assert_eq!(
        postgres_count(
            &runtime,
            "SELECT COUNT(*) AS value FROM r3_22_runtime_probe",
        )
        .await,
        1
    );

    let configured_timeouts = postgres_timeout_settings(&runtime).await;
    assert_eq!(configured_timeouts.statement_timeout_ms, 1_000);
    assert_eq!(configured_timeouts.idle_transaction_timeout_ms, 1_000);
    let deadline_count = runtime.snapshot().operation_deadline_exceeded;
    let statement_timeout =
        run_postgres_batch(&runtime, "SET statement_timeout = 100; SELECT pg_sleep(1);").await;
    assert!(matches!(
        statement_timeout,
        Err(PersistenceError::Execution { .. })
    ));
    assert_eq!(
        runtime.snapshot().operation_deadline_exceeded,
        deadline_count,
        "server statement_timeout must fire before the runtime deadline"
    );

    let idle_disconnect = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(connection) = connection else {
                    panic!("PostgreSQL runtime test requires a PostgreSQL runtime");
                };
                connection
                    .batch_execute(
                        "SET statement_timeout = 0; \
                         SET idle_in_transaction_session_timeout = 100;",
                    )
                    .await
                    .map_err(|_| postgres_execution_error())?;
                connection
                    .transaction::<(), diesel::result::Error, _>(async move |connection| {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        connection.batch_execute("SELECT 1;").await
                    })
                    .await
                    .map_err(|_| postgres_execution_error())
            })
        })
        .await;
    assert!(matches!(
        idle_disconnect,
        Err(PersistenceError::Execution { .. })
    ));
    assert_eq!(
        postgres_count(&runtime, "SELECT 1::bigint AS value").await,
        1,
        "pool must replace the server-terminated transaction connection"
    );
    let recovered_timeouts = postgres_timeout_settings(&runtime).await;
    assert_eq!(recovered_timeouts.statement_timeout_ms, 1_000);
    assert_eq!(recovered_timeouts.idle_transaction_timeout_ms, 1_000);
    assert!(runtime.snapshot().last_recovery_at_ms.is_some());
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres_background_capacity_four_preserves_foreground_fairness() {
    let mut resource = crate::test_support::fresh::OwnedPostgres::new();
    let database_url = resource.url().to_owned();
    let version = resource
        .database
        .text("SELECT current_setting('server_version_num') AS value");
    assert!(version.starts_with("170"));
    let database =
        TestDatabase::new_postgres_with_config(&database_url, 5, runtime_config(8)).await;
    let runtime = database.runtime();
    assert_eq!(runtime.backend(), DatabaseBackendKind::Postgres);
    assert_eq!(runtime.background_capacity(), 4);

    let mut background_holders = Vec::new();
    for _ in 0..4 {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        background_holders.push((
            hold_operation(
                Arc::clone(&runtime),
                DatabaseWorkload::Background,
                Arc::clone(&started),
                Arc::clone(&release),
            ),
            release,
        ));
        started.notified().await;
    }
    assert_eq!(runtime.snapshot().active, 4);

    let foreground_holder_started = Arc::new(Notify::new());
    let foreground_holder_release = Arc::new(Notify::new());
    let foreground_holder = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&foreground_holder_started),
        Arc::clone(&foreground_holder_release),
    );
    foreground_holder_started.notified().await;
    assert_eq!(runtime.snapshot().active, 5);

    let queued_background_started = Arc::new(Notify::new());
    let queued_background_release = Arc::new(Notify::new());
    let queued_background = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Background,
        Arc::clone(&queued_background_started),
        Arc::clone(&queued_background_release),
    );
    wait_for_snapshot(&runtime, |snapshot| snapshot.waiting == 1).await;

    let queued_foreground_started = Arc::new(Notify::new());
    let queued_foreground_release = Arc::new(Notify::new());
    let queued_foreground = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&queued_foreground_started),
        Arc::clone(&queued_foreground_release),
    );
    wait_for_snapshot(&runtime, |snapshot| {
        snapshot.waiting == 2 && snapshot.waiting_foreground == 1
    })
    .await;

    foreground_holder_release.notify_one();
    queued_foreground_started.notified().await;
    let foreground_first = runtime.snapshot();
    assert_eq!(foreground_first.active, 5);
    assert_eq!(foreground_first.waiting, 1);
    assert_eq!(foreground_first.waiting_foreground, 0);

    queued_foreground_release.notify_one();
    background_holders[0].1.notify_one();
    queued_background_started.notified().await;
    queued_background_release.notify_one();
    for (_, release) in background_holders.iter().skip(1) {
        release.notify_one();
    }

    foreground_holder.await.unwrap().unwrap();
    queued_foreground.await.unwrap().unwrap();
    queued_background.await.unwrap().unwrap();
    for (holder, _) in background_holders {
        holder.await.unwrap().unwrap();
    }
    let drained = runtime.snapshot();
    assert_eq!(drained.active, 0);
    assert_eq!(drained.waiting, 0);
}

#[tokio::test]
async fn nested_acquisition_is_rejected_without_entering_the_waiter_queue() {
    let database = TestDatabase::new_sqlite("runtime-nested.sqlite", 2, runtime_config(4)).await;
    let runtime = database.runtime();
    let nested_runtime = Arc::clone(&runtime);
    let nested = runtime
        .run(DatabaseWorkload::Foreground, move |_connection| {
            Box::pin(async move {
                nested_runtime
                    .run(DatabaseWorkload::Foreground, |_connection| {
                        Box::pin(async { Ok(()) })
                    })
                    .await
            })
        })
        .await;
    assert_eq!(nested, Err(PersistenceError::NestedOperation));
    assert_eq!(runtime.snapshot().waiting, 0);
}

#[tokio::test]
async fn caller_cancellation_keeps_started_operation_tracked_until_shutdown_drain() {
    let database = TestDatabase::new_sqlite("runtime-cancel.sqlite", 1, runtime_config(2)).await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let caller = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&started),
        Arc::clone(&release),
    );
    started.notified().await;
    caller.abort();
    let _ = caller.await;
    assert_eq!(runtime.snapshot().active, 1);

    let drain_runtime = Arc::clone(&runtime);
    let mut drain = tokio::spawn(async move { drain_runtime.close_and_drain().await });
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut drain)
            .await
            .is_err(),
        "shutdown must wait for the started operation"
    );
    release.notify_one();
    drain.await.expect("drain task should join");
    assert_eq!(runtime.snapshot().active, 0);
    assert_eq!(
        runtime
            .run(DatabaseWorkload::Foreground, |_connection| {
                Box::pin(async { Ok(()) })
            })
            .await,
        Err(PersistenceError::ShuttingDown)
    );
}

#[tokio::test(start_paused = true)]
async fn expired_shutdown_deadline_reports_unfinished_operation_and_repeat_is_bounded() {
    let database =
        TestDatabase::new_sqlite("runtime-expired-shutdown.sqlite", 1, runtime_config(2)).await;
    let runtime = database.runtime();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let caller = hold_operation(
        Arc::clone(&runtime),
        DatabaseWorkload::Foreground,
        Arc::clone(&started),
        Arc::clone(&release),
    );
    started.notified().await;
    caller.abort();
    let _ = caller.await;

    let report = runtime
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(!report.completed);
    assert_eq!(report.completed_count, 0);
    assert!(report.timed_out);
    assert_eq!(report.aborted, 0);
    assert_eq!(report.unfinished, 1);
    assert!(runtime.snapshot().shutting_down);

    let repeated = runtime
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(repeated.timed_out);
    assert_eq!(repeated.unfinished, 1);

    release.notify_one();
    while runtime.snapshot().active != 0 {
        tokio::task::yield_now().await;
    }
    let reaped = runtime
        .close_and_drain_until(tokio::time::Instant::now())
        .await;
    assert!(reaped.completed);
    assert_eq!(reaped.completed_count, 1);
    assert_eq!(reaped.unfinished, 0);
}

#[tokio::test]
async fn operation_admitted_before_shutdown_cannot_register_after_drain() {
    let database =
        TestDatabase::new_sqlite("runtime-register-after-drain.sqlite", 1, runtime_config(2)).await;
    let runtime = database.runtime();
    let admission = runtime
        .admit(DatabaseWorkload::Foreground, false)
        .await
        .expect("operation should be admitted while runtime is open");

    runtime.close_and_drain().await;
    let registration = ActiveOperationGuard::try_new(Arc::clone(&runtime.inner), admission);
    assert!(registration.is_err());
    assert_eq!(runtime.snapshot().active, 0);
    assert!(runtime.snapshot().shutting_down);
}

#[tokio::test]
async fn operation_deadline_is_observed_without_dropping_the_started_future() {
    let mut config = runtime_config(2);
    config.operation_deadline_seconds = 1;
    let database = TestDatabase::new_sqlite("runtime-deadline.sqlite", 1, config).await;
    let runtime = database.runtime();
    let completed = Arc::new(AtomicBool::new(false));
    let completed_in_operation = Arc::clone(&completed);
    let result = runtime
        .run(DatabaseWorkload::Foreground, move |_connection| {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_millis(1_100)).await;
                completed_in_operation.store(true, Ordering::Release);
                Ok(())
            })
        })
        .await;
    assert_eq!(
        result,
        Err(PersistenceError::OperationDeadlineExceeded {
            backend: DatabaseBackendKind::Sqlite,
            workload: DatabaseWorkload::Foreground,
        })
    );
    assert!(completed.load(Ordering::Acquire));
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.active, 0);
    assert_eq!(snapshot.operation_deadline_exceeded, 1);
}

#[tokio::test]
async fn blocking_sqlite_query_keeps_tokio_scheduler_runnable() {
    let database =
        TestDatabase::new_sqlite("runtime-non-blocking.sqlite", 1, runtime_config(2)).await;
    let runtime = database.runtime();
    let function = BlockingSqliteFunction::new();
    let operation_function = function.clone();
    let operation = tokio::spawn(async move {
        runtime
            .run(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    register_blocking_sqlite_function(
                        connection,
                        "r3_22_scheduler_probe",
                        operation_function,
                        DatabaseWorkload::Foreground,
                    )
                    .await?;
                    let RuntimeConnection::Sqlite(connection) = connection else {
                        panic!("scheduler probe requires a SQLite runtime");
                    };
                    diesel_async::RunQueryDsl::get_result::<CountValue>(
                        diesel::sql_query("SELECT r3_22_scheduler_probe() AS value"),
                        &mut **connection,
                    )
                    .await
                    .map(|row| row.value)
                    .map_err(|_| {
                        PersistenceError::execution(
                            DatabaseBackendKind::Sqlite,
                            DatabaseWorkload::Foreground,
                        )
                    })
                })
            })
            .await
    });

    function.wait_until_started().await;
    let scheduler_ticks = Arc::new(AtomicUsize::new(0));
    let ticker_ticks = Arc::clone(&scheduler_ticks);
    let ticker = tokio::spawn(async move {
        for _ in 0..32 {
            tokio::task::yield_now().await;
            ticker_ticks.fetch_add(1, Ordering::AcqRel);
        }
    });
    tokio::time::timeout(Duration::from_millis(250), ticker)
        .await
        .expect("Tokio ticker must progress while SQLite is blocked")
        .expect("Tokio ticker should join");
    assert_eq!(scheduler_ticks.load(Ordering::Acquire), 32);
    assert!(
        !operation.is_finished(),
        "SQLite query must still be blocked while the Tokio ticker progresses"
    );

    function.release();
    assert_eq!(
        operation
            .await
            .expect("SQLite scheduler probe should join")
            .expect("SQLite scheduler probe should succeed"),
        1
    );
}

#[tokio::test]
async fn overdue_sqlite_writes_reach_deterministic_commit_and_rollback() {
    let mut config = runtime_config(2);
    config.operation_deadline_seconds = 1;
    let database = TestDatabase::new_sqlite("runtime-write-deadline.sqlite", 1, config).await;
    // Fixture DDL precedes the deadline experiment. Its scheduling under a
    // loaded test runner must not consume the one-second runtime budget.
    crate::test_support::SqliteFixtureConnection::connect(database.database_url())
        .unwrap()
        .batch_execute(
            "CREATE TABLE runtime_deadline_write (id BIGINT PRIMARY KEY, value BIGINT NOT NULL);",
        )
        .expect("deadline write table should create");
    let runtime = database.runtime();
    tokio::time::pause();

    let commit_function = BlockingSqliteFunction::new();
    let operation_function = commit_function.clone();
    let commit_runtime = Arc::clone(&runtime);
    let commit = tokio::spawn(async move {
        commit_runtime
            .run(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    register_blocking_sqlite_function(
                        connection,
                        "r3_22_commit_probe",
                        operation_function,
                        DatabaseWorkload::Foreground,
                    )
                    .await?;
                    let backend = connection.backend();
                    db_transaction!(connection as conn, {
                        conn.batch_execute(
                            "INSERT INTO runtime_deadline_write (id, value) VALUES (1, 10);",
                        )
                        .await?;
                        diesel_async::RunQueryDsl::get_result::<CountValue>(
                            diesel::sql_query("SELECT r3_22_commit_probe() AS value"),
                            &mut **conn,
                        )
                        .await?;
                        Ok::<_, diesel::result::Error>(())
                    })
                    .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))
                })
            })
            .await
    });
    commit_function.wait_until_started().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    while runtime.snapshot().operation_deadline_exceeded < 1 {
        tokio::task::yield_now().await;
    }
    assert_eq!(runtime.snapshot().active, 1);
    commit_function.release();
    assert_eq!(
        commit.await.expect("overdue commit should join"),
        Err(PersistenceError::OperationDeadlineExceeded {
            backend: DatabaseBackendKind::Sqlite,
            workload: DatabaseWorkload::Foreground,
        })
    );

    let rollback_function = BlockingSqliteFunction::new();
    let operation_function = rollback_function.clone();
    let rollback_runtime = Arc::clone(&runtime);
    let rollback = tokio::spawn(async move {
        rollback_runtime
            .run(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    register_blocking_sqlite_function(
                        connection,
                        "r3_22_rollback_probe",
                        operation_function,
                        DatabaseWorkload::Foreground,
                    )
                    .await?;
                    let backend = connection.backend();
                    db_transaction!(connection as conn, {
                        conn.batch_execute(
                            "INSERT INTO runtime_deadline_write (id, value) VALUES (2, 20);",
                        )
                        .await?;
                        diesel_async::RunQueryDsl::get_result::<CountValue>(
                            diesel::sql_query("SELECT r3_22_rollback_probe() AS value"),
                            &mut **conn,
                        )
                        .await?;
                        Err::<(), _>(diesel::result::Error::RollbackTransaction)
                    })
                    .map_err(|_| {
                        PersistenceError::execution(backend, DatabaseWorkload::Foreground)
                    })?;
                    Ok(())
                })
            })
            .await
    });
    rollback_function.wait_until_started().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    while runtime.snapshot().operation_deadline_exceeded < 2 {
        tokio::task::yield_now().await;
    }
    assert_eq!(runtime.snapshot().active, 1);
    rollback_function.release();
    assert_eq!(
        rollback.await.expect("overdue rollback should join"),
        Err(PersistenceError::OperationDeadlineExceeded {
            backend: DatabaseBackendKind::Sqlite,
            workload: DatabaseWorkload::Foreground,
        })
    );

    let count = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountValue>(
                        diesel::sql_query("SELECT COUNT(*) AS value FROM runtime_deadline_write"),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.value)
                    .map_err(|_| PersistenceError::execution(backend, DatabaseWorkload::Foreground))
                })
            })
        })
        .await
        .expect("deadline write count should query");
    assert_eq!(
        count, 1,
        "overdue commit persists and overdue rollback does not"
    );
    assert_eq!(runtime.snapshot().active, 0);
}

#[tokio::test]
async fn sqlite_busy_failure_recovers_after_the_write_lock_is_released() {
    let database =
        TestDatabase::new_sqlite("runtime-busy-recovery.sqlite", 1, runtime_config(2)).await;
    database
        .execute_sqlite_batch(
            "CREATE TABLE runtime_busy_write (id BIGINT PRIMARY KEY, value BIGINT NOT NULL);",
        )
        .await
        .expect("busy recovery table should create");
    let runtime = database.runtime();
    let mut lock_connection = SqliteConnection::establish(database.database_url())
        .expect("write-lock fixture connection should open without rerunning startup checks");
    lock_connection
        .batch_execute(
            "BEGIN IMMEDIATE; INSERT INTO runtime_busy_write (id, value) VALUES (1, 10);",
        )
        .expect("fixture should hold a SQLite write lock");

    let failed = runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_execute!(connection as conn, no_models, {
                    conn.batch_execute("INSERT INTO runtime_busy_write (id, value) VALUES (2, 20);")
                        .await
                        .map_err(|_| {
                            PersistenceError::execution(backend, DatabaseWorkload::Foreground)
                        })
                })
            })
        })
        .await;
    assert!(matches!(failed, Err(PersistenceError::Execution { .. })));
    let degraded = runtime.snapshot();
    assert_eq!(degraded.execution_error, 1);
    assert_eq!(degraded.operation_deadline_exceeded, 0);

    lock_connection
        .batch_execute("COMMIT;")
        .expect("fixture write lock should release");
    runtime
        .run(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let backend = connection.backend();
                db_execute!(connection as conn, no_models, {
                    conn.batch_execute("INSERT INTO runtime_busy_write (id, value) VALUES (2, 20);")
                        .await
                        .map_err(|_| {
                            PersistenceError::execution(backend, DatabaseWorkload::Foreground)
                        })
                })
            })
        })
        .await
        .expect("SQLite write should recover after the lock is released");
    let recovered = runtime.snapshot();
    assert!(recovered.last_recovery_at_ms.is_some());
    assert_eq!(recovered.active, 0);
}

#[tokio::test]
async fn execution_error_then_success_records_recovery_without_sensitive_context() {
    let database = TestDatabase::new_sqlite("runtime-recovery.sqlite", 1, runtime_config(1)).await;
    let runtime = database.runtime();
    let failed = runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async {
                Err::<(), _>(PersistenceError::Execution {
                    backend: DatabaseBackendKind::Sqlite,
                    workload: DatabaseWorkload::Foreground,
                })
            })
        })
        .await;
    assert!(failed.is_err());
    let first_status_event = runtime
        .inner
        .telemetry
        .last_status_event_at_ms
        .load(Ordering::Relaxed);
    let second_failed = runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async {
                Err::<(), _>(PersistenceError::Execution {
                    backend: DatabaseBackendKind::Sqlite,
                    workload: DatabaseWorkload::Foreground,
                })
            })
        })
        .await;
    assert!(second_failed.is_err());
    assert_eq!(
        runtime
            .inner
            .telemetry
            .last_status_event_at_ms
            .load(Ordering::Relaxed),
        first_status_event,
        "degraded status events must be rate limited"
    );
    runtime
        .run(DatabaseWorkload::Foreground, |_connection| {
            Box::pin(async { Ok(()) })
        })
        .await
        .expect("recovery operation should succeed");
    let snapshot = runtime.snapshot();
    assert_eq!(snapshot.execution_error, 2);
    assert!(snapshot.last_error_at_ms.is_some());
    assert!(snapshot.last_success_at_ms.is_some());
    assert!(snapshot.last_recovery_at_ms.is_some());
    let rendered = format!("{runtime:?}");
    for forbidden in ["runtime-recovery.sqlite", "SELECT", "bind", "secret"] {
        assert!(!rendered.contains(forbidden));
    }
}

#[tokio::test]
async fn test_databases_are_explicit_and_isolated_without_task_local_selection() {
    let (left, right) = tokio::join!(
        TestDatabase::new_sqlite("left.sqlite", 1, runtime_config(1)),
        TestDatabase::new_sqlite("right.sqlite", 1, runtime_config(1)),
    );
    assert!(!Arc::ptr_eq(&left.runtime(), &right.runtime()));
    left.runtime().readiness_probe().await.unwrap();
    right.runtime().readiness_probe().await.unwrap();
}

#[tokio::test]
async fn sqlite_runtime_connections_apply_wal_foreign_keys_and_busy_timeout() {
    let database = TestDatabase::new_sqlite("runtime-session.sqlite", 1, runtime_config(1)).await;
    let runtime = database.runtime();
    let values = runtime
            .run(DatabaseWorkload::Foreground, |connection| {
                Box::pin(async move {
                    use diesel_async::RunQueryDsl as _;

                    let RuntimeConnection::Sqlite(connection) = connection else {
                        panic!("test runtime must use sqlite");
                    };
                    let journal = diesel::sql_query(
                        "SELECT CASE lower(journal_mode) WHEN 'wal' THEN 1 ELSE 0 END AS value FROM pragma_journal_mode",
                    )
                    .get_result::<CountValue>(&mut **connection)
                    .await
                    .map_err(|_| PersistenceError::execution(DatabaseBackendKind::Sqlite, DatabaseWorkload::Foreground))?
                    .value;
                    let foreign_keys = diesel::sql_query(
                        "SELECT foreign_keys AS value FROM pragma_foreign_keys",
                    )
                    .get_result::<CountValue>(&mut **connection)
                    .await
                    .map_err(|_| PersistenceError::execution(DatabaseBackendKind::Sqlite, DatabaseWorkload::Foreground))?
                    .value;
                    let busy_timeout = diesel::sql_query(
                        "SELECT timeout AS value FROM pragma_busy_timeout",
                    )
                    .get_result::<CountValue>(&mut **connection)
                    .await
                    .map_err(|_| PersistenceError::execution(DatabaseBackendKind::Sqlite, DatabaseWorkload::Foreground))?
                    .value;
                    Ok((journal, foreign_keys, busy_timeout))
                })
            })
            .await
            .expect("sqlite runtime pragmas should query");
    assert_eq!(values, (1, 1, 1_000));
}
