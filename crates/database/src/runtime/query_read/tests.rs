use super::*;
use crate::{DatabaseIoConfig, runtime::DatabaseBackendKind};
use tokio::sync::Notify;

async fn runtime() -> Arc<DatabaseRuntime> {
    Arc::new(
        DatabaseRuntime::connect(
            ":memory:",
            1,
            DatabaseIoConfig {
                max_waiters: 4,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 1,
                sqlite_busy_timeout_seconds: 1,
            },
            Arc::clone(crate::test_support::test_id_generator()),
        )
        .await
        .unwrap(),
    )
}

#[tokio::test]
async fn scope_extends_only_its_instance_and_foreground_deadline() {
    let first = runtime().await;
    let other = runtime().await;
    tokio::time::pause();
    for (database, workload, success) in [
        (first.clone(), DatabaseWorkload::Foreground, true),
        (other.clone(), DatabaseWorkload::Foreground, false),
        (first.clone(), DatabaseWorkload::Background, false),
    ] {
        let scope = QueryReadScope::new(&first, Duration::from_secs(300)).unwrap();
        let started = Arc::new(Notify::new());
        let entered = started.clone();
        let read = tokio::spawn(async move {
            scope
                .scope(database.run_test_operation(workload, move || {
                    Box::pin(async move {
                        entered.notify_one();
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        Ok(())
                    })
                }))
                .await
        });
        started.notified().await;
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(read.await.unwrap().is_ok(), success);
    }
    tokio::time::resume();
    first.close_and_drain().await;
    other.close_and_drain().await;
}

#[tokio::test]
async fn cancellation_keeps_accepted_backend_owned_until_it_really_ends() {
    let database = runtime().await;
    let scope = QueryReadScope::new(&database, Duration::from_secs(300)).unwrap();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (entered, exit, read_scope, owner) = (
        started.clone(),
        release.clone(),
        scope.clone(),
        database.clone(),
    );
    let read = tokio::spawn(async move {
        read_scope
            .scope(
                owner.run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        entered.notify_one();
                        exit.notified().await;
                        Ok(())
                    })
                }),
            )
            .await
    });
    started.notified().await;
    scope.cancel();
    tokio::task::yield_now().await;
    assert_eq!(database.snapshot().active, 1);
    assert!(!read.is_finished());
    release.notify_one();
    assert!(matches!(
        read.await.unwrap(),
        Err(PersistenceError::OperationDeadlineExceeded { .. })
    ));
    assert_eq!(database.snapshot().active, 0);
    database.close_and_drain().await;
}

#[tokio::test]
async fn scoped_queue_wait_uses_the_same_absolute_budget_and_cancel_never_starts_sql() {
    let database = runtime().await;
    let release = Arc::new(Notify::new());
    let started = Arc::new(Notify::new());
    let owner = database.clone();
    let entered = started.clone();
    let exit = release.clone();
    let held = tokio::spawn(async move {
        owner
            .run_test_operation(DatabaseWorkload::Foreground, move || {
                Box::pin(async move {
                    entered.notify_one();
                    exit.notified().await;
                    Ok(())
                })
            })
            .await
    });
    started.notified().await;
    tokio::time::pause();
    let scope = QueryReadScope::new(&database, Duration::from_secs(300)).unwrap();
    let (read_scope, owner) = (scope.clone(), database.clone());
    let queued = tokio::spawn(async move {
        read_scope
            .scope(
                owner
                    .run_test_operation(DatabaseWorkload::Foreground, || Box::pin(async { Ok(7) })),
            )
            .await
    });
    for _ in 0..20 {
        if database.snapshot().waiting == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(database.snapshot().waiting, 1);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert!(
        !queued.is_finished(),
        "old one-second admission must not preempt scoped reads"
    );
    scope.cancel();
    assert!(queued.await.unwrap().is_err());
    tokio::time::resume();
    release.notify_one();
    let _ = held.await.unwrap();
    assert_eq!(database.snapshot().waiting, 0);
    database.close_and_drain().await;
}

#[tokio::test]
async fn empty_and_expired_scopes_reject_before_backend_work() {
    let database = runtime().await;
    assert!(QueryReadScope::new(&database, Duration::ZERO).is_err());
    let scope = QueryReadScope::new(&database, Duration::from_millis(10)).unwrap();
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(11)).await;
    let result = scope
        .scope(
            database.run_test_operation(DatabaseWorkload::Foreground, || {
                Box::pin(async {
                    panic!("expired read must not run");
                    #[allow(unreachable_code)]
                    Ok(())
                })
            }),
        )
        .await;
    assert!(matches!(
        result,
        Err(PersistenceError::OperationDeadlineExceeded {
            backend: DatabaseBackendKind::Sqlite,
            ..
        })
    ));
    tokio::time::resume();
    database.close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires guarded loopback PostgreSQL 17 cyder_facts_query_read_test"]
async fn postgres17_transaction_deadline_and_reused_connection_settings() {
    use crate::test_support::TestDatabase;
    use diesel::{
        QueryableByName,
        sql_types::{BigInt, Text},
    };
    use diesel_async::{AsyncConnection, RunQueryDsl};
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_facts_query_read_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres_with_config(
        &url,
        1,
        DatabaseIoConfig {
            max_waiters: 4,
            queue_wait_timeout_seconds: 1,
            operation_deadline_seconds: 1,
            sqlite_busy_timeout_seconds: 1,
        },
    )
    .await;
    let runtime = database.runtime();
    #[derive(QueryableByName)]
    struct Value {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    #[derive(QueryableByName)]
    struct Current {
        #[diesel(sql_type=Text)]
        statement: String,
        #[diesel(sql_type=Text)]
        idle: String,
    }
    async fn settings(runtime: &DatabaseRuntime) -> (String, String) {
        runtime.run_db(DatabaseWorkload::Foreground,|connection|Box::pin(async move {
            let RuntimeConnection::Postgres(pg)=connection else {unreachable!()};
            let row=diesel::sql_query("SELECT current_setting('statement_timeout') AS statement,current_setting('idle_in_transaction_session_timeout') AS idle")
                .get_result::<Current>(&mut **pg).await.map_err(PersistenceError::from)?;
            Ok((row.statement,row.idle))
        })).await.unwrap()
    }
    let original = settings(&runtime).await;
    assert_eq!(original, ("1s".into(), "1s".into()));
    let scope = QueryReadScope::new(&runtime, Duration::from_secs(3)).unwrap();
    let value = scope
        .scope(runtime.run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(pg) = connection else {
                    unreachable!()
                };
                pg.transaction::<_, PersistenceError, _>(async move |pg| {
                    diesel::sql_query("SELECT 1::BIGINT AS value FROM pg_sleep(1.1)")
                        .get_result::<Value>(pg)
                        .await
                        .map(|row| row.value)
                        .map_err(PersistenceError::from)
                })
                .await
            })
        }))
        .await
        .unwrap();
    assert_eq!(value, 1);
    assert_eq!(settings(&runtime).await, original);
    let scope = QueryReadScope::new(&runtime, Duration::from_secs(3)).unwrap();
    let at = std::time::Instant::now();
    let later=scope.scope(runtime.run_db(DatabaseWorkload::Foreground,|connection|Box::pin(async move {
        let RuntimeConnection::Postgres(pg)=connection else {unreachable!()};
        pg.transaction::<_,PersistenceError,_>(async move |pg| {
            diesel::sql_query("SELECT 1::BIGINT AS value FROM pg_sleep(1.1)").get_result::<Value>(&mut *pg).await.map_err(PersistenceError::from)?;
            before_statement(&mut *pg).await?;
            let current=diesel::sql_query("SELECT current_setting('statement_timeout') AS statement,current_setting('idle_in_transaction_session_timeout') AS idle").get_result::<Current>(&mut *pg).await.map_err(PersistenceError::from)?;
            let remaining=current.statement.strip_suffix("ms").unwrap().parse::<u64>().unwrap();
            assert!(remaining>0 && remaining<=1900,"the second statement must use the remaining absolute budget");
            diesel::sql_query("SELECT 1::BIGINT AS value FROM pg_sleep(3)").get_result::<Value>(&mut *pg).await.map(|r|r.value).map_err(PersistenceError::from)
        }).await
    }))).await;
    assert!(later.is_err());
    assert!(
        at.elapsed() < Duration::from_secs(5),
        "a later statement cannot restart three seconds"
    );
    assert_eq!(settings(&runtime).await, original);
    let scope = QueryReadScope::new(&runtime, Duration::from_millis(50)).unwrap();
    let failed = scope
        .scope(runtime.run_db(DatabaseWorkload::Foreground, |connection| {
            Box::pin(async move {
                let RuntimeConnection::Postgres(pg) = connection else {
                    unreachable!()
                };
                pg.transaction::<_, PersistenceError, _>(async move |pg| {
                    diesel::sql_query("SELECT 1::BIGINT AS value FROM pg_sleep(0.5)")
                        .get_result::<Value>(pg)
                        .await
                        .map(|row| row.value)
                        .map_err(PersistenceError::from)
                })
                .await
            })
        }))
        .await;
    assert!(failed.is_err());
    assert_eq!(settings(&runtime).await, original);
    let scope = QueryReadScope::new(&runtime, Duration::from_secs(3)).unwrap();
    let panic = scope
        .scope(
            runtime.run_test_operation::<(), _>(DatabaseWorkload::Foreground, || {
                Box::pin(async {
                    panic!("bounded query read panic probe");
                    #[allow(unreachable_code)]
                    Ok(())
                })
            }),
        )
        .await;
    assert!(panic.is_err());
    assert_eq!(settings(&runtime).await, original);
    let scope = QueryReadScope::new(&runtime, Duration::from_secs(3)).unwrap();
    let construct_panic = scope
        .scope(
            runtime.run_db::<(), _>(DatabaseWorkload::Foreground, |_connection| {
                panic!("bounded read future construction panic")
            }),
        )
        .await;
    assert!(construct_panic.is_err());
    assert_eq!(settings(&runtime).await, original);
    runtime.close_and_drain().await;
}
