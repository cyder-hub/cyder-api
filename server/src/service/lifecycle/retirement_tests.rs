use super::*;

#[test]
fn retired_notification_owners_have_no_catalog_entries_or_shutdown_phase() {
    let names = TaskId::ALL.map(TaskId::as_str);
    assert_eq!(
        names,
        [
            "request_evidence_persistence",
            "request_artifact_writer",
            "request_artifact_reconciler",
            "catalog_memory_cache_cleanup",
            "fx_rate_refresh",
            "credit_replenishment",
            "manager_session_cleanup",
            "performance_log_writer",
        ]
    );
    assert_eq!(
        TaskId::ALL
            .iter()
            .filter(|id| id.policy() == TaskPolicy::Critical)
            .count(),
        1
    );
    assert!(
        !shutdown::PersistenceShutdownPhase::ORDERED
            .iter()
            .any(|phase| phase.as_str().contains("operations"))
    );
}

fn retired_table_count(db: &cyder_database::TestDatabase) -> i64 {
    use diesel::{QueryableByName, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap()
        .get_result::<Count>("SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND (name LIKE 'operations_%' OR name IN ('credit_balance_projection','request_diagnostic_context'))").unwrap().value
}

#[tokio::test]
async fn native_workers_never_create_retired_queue_or_wallet_projection_tables() {
    use crate::service::bootstrap::TestAppStateBuilder;
    let db = cyder_database::TestDatabase::new_sqlite_default("native-retired-owners.sqlite").await;
    assert_eq!(retired_table_count(&db), 0);
    let app = Arc::new(TestAppStateBuilder::new(db.clone()).build().await);
    app.start_background_workers().await.unwrap();
    let count = app.worker_count();
    app.start_background_workers().await.unwrap();
    assert_eq!(app.worker_count(), count);
    assert_eq!(app.task_supervision_snapshot().summary.unwrap().total, 8);
    assert!(
        app.proxy_lifecycle()
            .subscribe_critical_fault()
            .borrow()
            .is_none()
    );
    let report = app.proxy_lifecycle().shutdown(&app).await;
    assert!(report.completed, "{report:?}");
    assert_eq!(retired_table_count(&db), 0);
    assert_eq!(app.database().snapshot().active, 0);
    assert_eq!(app.lifecycle_snapshot().phase, ShutdownPhase::Exit);
}

#[tokio::test]
async fn app_composition_and_drain_do_not_require_retired_tables() {
    use crate::service::bootstrap::TestAppStateBuilder;
    let db = cyder_database::TestDatabase::new_sqlite_default("retired-tables-absent.sqlite").await;
    let builder = TestAppStateBuilder::new(db.clone());
    assert_eq!(retired_table_count(&db), 0);
    let app = Arc::new(builder.build().await);
    app.start_background_workers().await.unwrap();
    assert_eq!(app.task_supervision_snapshot().tasks.len(), 8);
    let report = app.proxy_lifecycle().shutdown(&app).await;
    assert!(report.completed, "{report:?}");
    assert_eq!(app.lifecycle_snapshot().phase, ShutdownPhase::Exit);
    assert_eq!(app.database().snapshot().active, 0);
}
