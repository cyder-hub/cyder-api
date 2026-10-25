use super::*;

#[test]
fn retired_notification_owners_have_no_catalog_entries_or_shutdown_phase() {
    let names = TaskId::ALL.map(TaskId::as_str);
    assert_eq!(
        names,
        [
            "request_evidence_persistence",
            "request_evidence_post_commit",
            "request_artifact_writer",
            "request_artifact_reconciler",
            "catalog_memory_cache_cleanup",
            "fx_rate_refresh",
            "credit_replenishment",
            "credit_runtime_reconciliation",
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

#[tokio::test]
async fn nonempty_retired_queue_is_cleared_by_upgrade_and_never_recreated_by_workers() {
    use crate::service::bootstrap::TestAppStateBuilder;
    use cyder_database::test_support::source29;
    use serde_json::Value;

    let db = source29::empty_sqlite("retired-operations.sqlite").await;
    let snapshot: Value = serde_json::from_str(include_str!(
        "../../../../crates/database/src/test_support/source29/data.json"
    ))
    .unwrap();
    let tables = [
        "operations_notification_settings",
        "operations_notification_gate",
        "operations_event",
        "operations_event_stage",
        "operations_notification_admission",
        "operations_notification_outbox",
        "operations_notification_attempt",
    ];
    let mut sql = String::from(
        "BEGIN; PRAGMA defer_foreign_keys=ON; DELETE FROM operations_notification_settings; DELETE FROM operations_notification_gate;",
    );
    for name in tables {
        let table = &snapshot[name];
        let columns = table["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| format!("\"{}\"", v.as_str().unwrap()))
            .collect::<Vec<_>>()
            .join(",");
        for row in table["rows"].as_array().unwrap() {
            let values = row
                .as_array()
                .unwrap()
                .iter()
                .map(|value| match value {
                    Value::Null => "NULL".into(),
                    Value::Number(n) => n.to_string(),
                    Value::String(text) => format!("'{}'", text.replace('\'', "''")),
                    _ => panic!("unsupported synthetic SQL value"),
                })
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!("INSERT INTO {name}({columns}) VALUES({values});"));
        }
    }
    sql.push_str("COMMIT;");
    db.execute_batch(sql).await.unwrap();
    let before = source29::fingerprints(&db);
    assert_eq!(before["operations_notification_outbox"]["rows"], 8);

    let app = Arc::new(TestAppStateBuilder::new(db.clone()).build().await);
    app.start_background_workers().await.unwrap();
    let count = app.worker_count();
    app.start_background_workers().await.unwrap();
    assert_eq!(app.worker_count(), count);
    assert_eq!(app.task_supervision_snapshot().summary.unwrap().total, 10);
    assert!(
        app.proxy_lifecycle()
            .subscribe_critical_fault()
            .borrow()
            .is_none()
    );
    let report = app.proxy_lifecycle().shutdown(&app).await;
    assert!(report.completed, "{report:?}");
    for name in tables {
        assert_eq!(
            source29::rows(
                &db,
                &format!(
                    "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE name='{name}'"
                )
            ),
            ["0"],
            "retired table recreated: {name}"
        );
    }
    assert_eq!(app.database().snapshot().active, 0);
    assert_eq!(app.lifecycle_snapshot().phase, ShutdownPhase::Exit);
}

#[tokio::test]
async fn app_composition_and_drain_do_not_require_retired_tables() {
    use crate::service::bootstrap::TestAppStateBuilder;
    let db = cyder_database::TestDatabase::new_sqlite_default("retired-tables-absent.sqlite").await;
    let builder = TestAppStateBuilder::new(db.clone());
    assert_eq!(
        cyder_database::test_support::source29::rows(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name LIKE 'operations_%'"
        ),
        ["0"]
    );
    let app = Arc::new(builder.build().await);
    app.start_background_workers().await.unwrap();
    assert_eq!(app.task_supervision_snapshot().tasks.len(), 10);
    let report = app.proxy_lifecycle().shutdown(&app).await;
    assert!(report.completed, "{report:?}");
    assert_eq!(app.lifecycle_snapshot().phase, ShutdownPhase::Exit);
    assert_eq!(app.database().snapshot().active, 0);
}
