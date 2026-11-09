use super::*;
use crate::service::lifecycle::{TaskId, TaskPolicy, TaskState, TaskSupervisor};

pub(super) async fn logger(
    root: PathBuf,
    config: PerformanceLogConfig,
) -> (PerformanceLog, Arc<TaskSupervisor>) {
    let supervisor = TaskSupervisor::new();
    let reporter = supervisor
        .register(
            TaskId::PerformanceLogWriter,
            TaskPolicy::Degradable,
            config.enabled,
        )
        .unwrap();
    (
        PerformanceLog::new(root, config, reporter).await,
        supervisor,
    )
}

pub(crate) async fn events(root: &Path) -> Vec<serde_json::Value> {
    let mut result = Vec::new();
    let mut files = tokio::fs::read_dir(root).await.unwrap();
    while let Some(file) = files.next_entry().await.unwrap() {
        if file
            .file_name()
            .to_str()
            .and_then(storage::file_time)
            .is_some()
        {
            for line in tokio::fs::read_to_string(file.path())
                .await
                .unwrap()
                .lines()
            {
                result.push(serde_json::from_str(line).unwrap());
            }
        }
    }
    result
}

async fn settle(log: &PerformanceLog, predicate: impl Fn(&PerformanceLogSnapshot) -> bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !predicate(&log.snapshot()) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn real_jsonl_is_bounded_private_and_drained_with_boot_and_loss_metadata() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("performance");
    let (log, supervisor) = logger(root.clone(), Default::default()).await;
    let mut event =
        PerformanceEvent::summary(Operation::SelfStatistics, 2_000_000, Outcome::Timeout);
    event.correlation_id = Some(Uuid::new_v4());
    event.sql_count = Some(3);
    event.sql_duration_us = Some(300_000);
    event.max_sql_duration_us = Some(300_000);
    event.stages = vec![
        StageTiming {
            stage: Stage::Sql,
            duration_us: 300_000,
            count: 3
        };
        MAX_DETAILS + 5
    ];
    assert!(log.record(event));
    settle(&log, |s| {
        s.queue_depth == 0 && s.state == CollectorState::Running
    })
    .await;
    let report = log
        .close_and_drain_until(Deadline::now() + Duration::from_secs(5))
        .await;
    assert!(report.completed);
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::PerformanceLogWriter.index()].state,
        TaskState::Stopped
    );
    assert!(
        log.close_and_drain_until(Deadline::now() + Duration::from_secs(1))
            .await
            .completed
    );
    assert_eq!(
        log.snapshot().state,
        CollectorState::Stopped,
        "repeated close is idempotent"
    );
    let records = events(&root).await;
    assert!(records.iter().any(|r| r["kind"] == "BOOT"));
    assert!(records.iter().any(|r| r["kind"] == "SHUTDOWN"));
    let request = records.iter().find(|r| r["kind"] == "REQUEST").unwrap();
    assert_eq!(
        request
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from([
            "build_version",
            "instance_id",
            "boot_id",
            "utc_ms",
            "source",
            "kind",
            "operation",
            "correlation_id",
            "parent_id",
            "server_correlation_id",
            "user_id",
            "reported_client_loss",
            "reported_client_loss_unconfirmed",
            "reported_client_loss_saturated",
            "outcome",
            "duration_us",
            "query_span_ms",
            "filter_kinds",
            "page_size",
            "returned_rows",
            "sql_count",
            "sql_duration_us",
            "database_pending_operations",
            "max_sql_duration_us",
            "sql_error_count",
            "overlapping_sql",
            "database_operation_id",
            "completed_after_caller",
            "database_backend",
            "slow_database",
            "stages",
            "omitted_stages",
            "unavailable_stages",
            "collector"
        ])
    );
    assert!(request["collector"].is_null());
    assert!(request["parent_id"].is_null());
    assert_eq!(request["build_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(request["stages"].as_array().unwrap().len(), MAX_DETAILS);
    assert_eq!(request["omitted_stages"], 5);
    assert_eq!(request["sql_count"], 3);
    assert_eq!(request["slow_database"], true);
    assert!(
        request["unavailable_stages"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("SORT"))
    );
    assert!(
        !request["unavailable_stages"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("SQL"))
    );
    let boot = records.iter().find(|r| r["kind"] == "BOOT").unwrap();
    assert_eq!(boot["collector"]["settings"]["enabled"], true);
    assert_eq!(boot["collector"]["previous_boot_tail_loss_unknown"], true);
    assert_eq!(boot["collector"]["sql_duration_is_database_cpu"], false);
    let text = serde_json::to_string(&records).unwrap();
    for forbidden in [
        "jwt_secret",
        "encryption_key",
        "password",
        "request_body",
        "SELECT",
        temp.path().to_str().unwrap(),
    ] {
        assert!(!text.contains(forbidden), "unexpected metadata {forbidden}");
    }
    for record in records {
        assert!(serde_json::to_vec(&record).unwrap().len() < event::MAX_EVENT_BYTES);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            tokio::fs::metadata(&root)
                .await
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let mut files = tokio::fs::read_dir(&root).await.unwrap();
        while let Some(file) = files.next_entry().await.unwrap() {
            assert_eq!(
                file.metadata().await.unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}

#[tokio::test]
async fn disabled_writer_creates_nothing_and_does_not_collect() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("absent/performance");
    let (log, supervisor) = logger(
        root.clone(),
        PerformanceLogConfig {
            enabled: false,
            ..Default::default()
        },
    )
    .await;
    assert!(!log.record(PerformanceEvent::summary(
        Operation::Dashboard,
        1,
        Outcome::Success
    )));
    assert_eq!(log.snapshot().state, CollectorState::Disabled);
    assert!(!root.exists());
    assert_eq!(
        supervisor.snapshot().tasks[TaskId::PerformanceLogWriter.index()].state,
        TaskState::Disabled
    );
    assert!(log.close_and_drain_until(Deadline::now()).await.completed);
    assert!(!root.exists());
}

#[tokio::test]
async fn full_queue_never_waits_and_loss_is_persisted() {
    let temp = tempfile::tempdir().unwrap();
    let (log, _) = logger(
        temp.path().join("performance"),
        PerformanceLogConfig {
            queue_capacity: 1,
            ..Default::default()
        },
    )
    .await;
    assert!(log.record(PerformanceEvent::summary(
        Operation::Records,
        10,
        Outcome::Success
    )));
    assert!(!log.record(PerformanceEvent::summary(
        Operation::Records,
        10,
        Outcome::Success
    )));
    assert_eq!(log.snapshot().losses.queue_full, 1);
    settle(&log, |s| s.queue_depth == 0).await;
    assert!(
        log.close_and_drain_until(Deadline::now() + Duration::from_secs(5))
            .await
            .completed
    );
    assert!(
        events(log.root())
            .await
            .iter()
            .any(|r| r["collector"]["losses"]["queue_full"] == 1)
    );
    assert!(!log.record(PerformanceEvent::summary(
        Operation::Records,
        10,
        Outcome::Success
    )));
    assert_eq!(log.snapshot().losses.after_close, 1);
}

#[tokio::test]
async fn byte_admission_is_independent_of_item_capacity() {
    let temp = tempfile::tempdir().unwrap();
    let (log, _) = logger(
        temp.path().join("performance"),
        PerformanceLogConfig {
            queue_capacity: 65_536,
            ..Default::default()
        },
    )
    .await;
    let mut event = PerformanceEvent::summary(Operation::Records, u64::MAX, Outcome::Failure);
    event.stages = vec![
        StageTiming {
            stage: Stage::Aggregate,
            duration_us: u64::MAX,
            count: u64::MAX
        };
        MAX_DETAILS
    ];
    for _ in 0..65_536 {
        if !log.record(event.clone()) {
            break;
        }
    }
    let snapshot = log.snapshot();
    assert_eq!(snapshot.losses.byte_limit, 1);
    assert!(snapshot.buffered_bytes <= MAX_BUFFERED_BYTES);
    assert!(snapshot.queue_depth < 65_536);
    // Exercise bounded forced shutdown without draining a large queue.
    let report = log.close_and_drain_until(Deadline::now()).await;
    assert!(report.timed_out);
    assert!(report.unfinished > 0);
    assert!(log.snapshot().tail_loss_unknown);
}

#[tokio::test]
async fn unusable_directory_is_degraded_without_critical_failure() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("occupied");
    tokio::fs::write(&root, b"operator file must remain")
        .await
        .unwrap();
    let (log, supervisor) = logger(root.clone(), Default::default()).await;
    assert!(log.record(PerformanceEvent::summary(
        Operation::Records,
        10,
        Outcome::Success
    )));
    settle(&log, |s| s.io_failures > 0 && s.queue_depth == 0).await;
    assert_eq!(log.snapshot().state, CollectorState::Degraded);
    assert!(supervisor.subscribe_critical_fault().borrow().is_none());
    assert_eq!(
        tokio::fs::read(&root).await.unwrap(),
        b"operator file must remain"
    );
    assert!(
        log.close_and_drain_until(Deadline::now() + Duration::from_secs(5))
            .await
            .completed
    );
    assert!(log.snapshot().losses.io_unconfirmed > 0);
}

#[tokio::test]
async fn restart_preserves_instance_and_separates_boots() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("performance");
    let (first, _) = logger(root.clone(), Default::default()).await;
    first.record(PerformanceEvent::summary(
        Operation::Dashboard,
        1,
        Outcome::Success,
    ));
    settle(&first, |s| s.queue_depth == 0).await;
    first
        .close_and_drain_until(Deadline::now() + Duration::from_secs(5))
        .await;
    let (second, _) = logger(root.clone(), Default::default()).await;
    second.record(PerformanceEvent::summary(
        Operation::Dashboard,
        1,
        Outcome::Success,
    ));
    settle(&second, |s| s.queue_depth == 0).await;
    second
        .close_and_drain_until(Deadline::now() + Duration::from_secs(5))
        .await;
    assert_eq!(first.snapshot().instance_id, second.snapshot().instance_id);
    assert_ne!(first.snapshot().boot_id, second.snapshot().boot_id);
    assert_eq!(
        events(&root)
            .await
            .iter()
            .filter(|r| r["kind"] == "REQUEST")
            .count(),
        2
    );
}

#[tokio::test]
async fn rotation_and_retention_preserve_active_and_unrelated_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("performance");
    let now = 1_800_000_000_000;
    let config = PerformanceLogConfig {
        rotate_size_mib: 1,
        max_total_size_mib: 1,
        ..Default::default()
    };
    let mut sink = storage::Storage::new(
        root.clone(),
        config,
        Uuid::new_v4(),
        Arc::new(RwLock::new(())),
    )
    .await
    .unwrap();
    tokio::fs::write(root.join("unrelated-private.txt"), b"must remain")
        .await
        .unwrap();
    sink.rotate(now, b"{}\n").await.unwrap();
    sink.append(&vec![b'x'; 900_000]).await.unwrap();
    assert!(sink.needs_rotation(now, 200_000));
    sink.rotate(now, b"{}\n").await.unwrap();
    sink.append(&vec![b'x'; 200_000]).await.unwrap();
    let inventory = sink.prune(now).await.unwrap();
    assert_eq!(
        inventory.files, 1,
        "space deletes only the oldest closed file"
    );
    assert!(inventory.bytes <= 1024 * 1024);
    assert!(sink.needs_rotation(now + 86_400_000, 1));
    sink.rotate(now + 31 * 86_400_000, b"{}\n").await.unwrap();
    assert_eq!(
        sink.prune(now + 31 * 86_400_000).await.unwrap().files,
        1,
        "age applies even below the space cap"
    );
    assert_eq!(
        tokio::fs::read(root.join("unrelated-private.txt"))
            .await
            .unwrap(),
        b"must remain"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn real_disk_write_error_is_not_a_successful_flush() {
    let temp = tempfile::tempdir().unwrap();
    let mut sink = storage::Storage::new(
        temp.path().join("performance"),
        Default::default(),
        Uuid::new_v4(),
        Arc::new(RwLock::new(())),
    )
    .await
    .unwrap();
    sink.replace_file_for_test(
        tokio::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .await
            .unwrap(),
    );
    sink.append(b"bounded performance event\n").await.unwrap();
    assert!(
        sink.flush().await.is_err(),
        "real ENOSPC must remain observable"
    );
    assert_eq!(
        sink.unflushed, 1,
        "failed flush cannot claim durable completion"
    );
}

#[tokio::test]
async fn blocked_file_owner_is_aborted_within_absolute_shutdown_deadline() {
    let temp = tempfile::tempdir().unwrap();
    let (log, _) = logger(temp.path().join("performance"), Default::default()).await;
    let hold = log.file_boundary.write().await;
    assert!(log.record(PerformanceEvent::summary(
        Operation::Records,
        1,
        Outcome::Success
    )));
    tokio::task::yield_now().await;
    let deadline = Deadline::now() + Duration::from_millis(20);
    let report = log.close_and_drain_until(deadline).await;
    assert!(report.timed_out && report.aborted == 1 && report.unfinished == 1);
    assert!(
        log.worker.lock().await.is_some(),
        "JoinHandle stays with the owner for reaping"
    );
    drop(hold);
    log.close_and_drain_until(Deadline::now() + Duration::from_secs(1))
        .await;
}

#[test]
fn performance_operations_are_the_ten_current_producers() {
    for name in [
        "MANAGEMENT_STATISTICS",
        "DASHBOARD",
        "PROVIDER_RUNTIME",
        "SELF_HOME",
        "SELF_STATISTICS",
        "SELF_CREDIT",
        "RECORDS",
        "COST_ANALYSIS",
        "TERMINAL_PERSISTENCE",
        "COLLECTOR",
    ] {
        let operation: Operation = serde_json::from_value(serde_json::json!(name)).unwrap();
        assert_eq!(serde_json::to_value(operation).unwrap(), name);
    }
    for name in ["OPERATIONS_EVALUATION", "PERFORMANCE_EXPORT", "UNKNOWN"] {
        assert!(serde_json::from_value::<Operation>(serde_json::json!(name)).is_err());
    }
}
