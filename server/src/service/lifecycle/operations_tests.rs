use super::*;
use crate::service::{
    bootstrap::TestAppStateBuilder,
    operation_audit::VerifiedOperationActor,
    operations::{events::EventCommand, settings::NotificationSettingsUpdate},
};
use cyder_database::{
    TestDatabase, operations::OperationsRepository, startup::StartupDatabaseConnection,
};
use cyder_domain::{
    credit::AccountCurrency,
    operations::*,
    user::{UserIdentity, UserOperation, UserRole},
};
use tokio::io::AsyncReadExt;
async fn app(name: &str) -> Arc<AppState> {
    let db = TestDatabase::new_sqlite_default(name).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            Duration::from_secs(5),
            db.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    Arc::new(
        TestAppStateBuilder::new(db)
            .enable_operations_workers()
            .build()
            .await,
    )
}
fn actor(permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "ops_lifecycle_admin").unwrap(),
        UserRole::Admin,
        permission,
    )
    .unwrap()
}
fn settings(revision: i64, smtp_port: Option<u16>) -> NotificationSettingsUpdate {
    let smtp=smtp_port.map(|port|serde_json::json!({"enabled":true,"host":"127.0.0.1","port":port,"security":"REQUIRED_STARTTLS","sender":"ops@example.invalid","recipients":["first@example.invalid"]}));
    serde_json::from_value(serde_json::json!({"expected_revision":revision,"webhook_enabled":false,"smtp":smtp,"rules":[],"webhook_url":{"action":"KEEP"},"webhook_signing_key":{"action":"KEEP"},
        "smtp_username":if smtp.is_some(){serde_json::json!({"action":"REPLACE","value":"PRIVATE_SMTP_USER"})}else{serde_json::json!({"action":"KEEP"})},
        "smtp_password":if smtp.is_some(){serde_json::json!({"action":"REPLACE","value":"PRIVATE_SMTP_PASSWORD"})}else{serde_json::json!({"action":"KEEP"})}})).unwrap()
}
#[tokio::test]
async fn empty_operations_configuration_has_registered_tasks_and_two_idle_owners() {
    let app = app("ops-life-empty.sqlite").await;
    app.start_background_workers().await.unwrap();
    let count = app.worker_count();
    app.start_background_workers().await.unwrap();
    assert_eq!(app.worker_count(), count);
    let snapshot = app.task_supervision_snapshot();
    assert_eq!(snapshot.tasks.len(), super::TASK_COUNT);
    assert_eq!(snapshot.summary.unwrap().total, super::TASK_COUNT);
    for task in [TaskId::OpsEventEvaluation, TaskId::OpsNotificationDelivery] {
        let task = snapshot.tasks[task.index()];
        assert_eq!(task.policy, TaskPolicy::Degradable);
        assert_eq!(task.state, TaskState::Running);
    }
    assert!(
        app.proxy_lifecycle()
            .subscribe_critical_fault()
            .borrow()
            .is_none()
    );
    let settings = OperationsRepository::settings(app.database())
        .await
        .unwrap();
    assert!(!settings.settings.webhook.enabled);
    assert!(settings.settings.smtp.is_none());
    app.shutdown_persistence().await;
    let snapshot = app.task_supervision_snapshot();
    for task in [TaskId::OpsEventEvaluation, TaskId::OpsNotificationDelivery] {
        assert_eq!(snapshot.tasks[task.index()].state, TaskState::Stopped);
    }
    assert_eq!(app.database().snapshot().active, 0);
}
#[tokio::test]
async fn existing_evaluation_owner_cleans_aged_events_and_preserves_active_incidents() {
    let app = app("ops-life-retention.sqlite").await;
    for id in [100, 101] {
        let mut event = OperationsEvent::active(
            EventId::new(id).unwrap(),
            EventKey {
                rule: RuleKind::CredentialAuthentication,
                scope: EventScope::Credential {
                    credential_id: id + 100,
                },
            },
            EventEvidence {
                affected_count: 1,
                window_start_ms: 0,
                window_end_ms: 0,
                sample_requests: vec![],
            },
            false,
            0,
        )
        .unwrap();
        OperationsRepository::apply_event(app.database(), event.clone(), None, vec![], None, 0)
            .await
            .unwrap();
        if id == 100 {
            event.close_by_configuration(1).unwrap();
            OperationsRepository::apply_event(app.database(), event, Some(1), vec![], None, 1)
                .await
                .unwrap();
        }
    }
    app.start_background_workers().await.unwrap();
    assert_eq!(
        app.task_supervision_snapshot().tasks.len(),
        super::TASK_COUNT
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(
                OperationsRepository::event(app.database(), EventId::new(100).unwrap()).await,
                Err(cyder_database::operations::OperationsRepositoryError::NotFound)
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::event(app.database(), EventId::new(101).unwrap())
            .await
            .unwrap()
            .event
            .lifecycle(),
        EventLifecycle::Active
    );
    app.shutdown_persistence().await;
    assert_eq!(
        app.task_supervision_snapshot().tasks[TaskId::OpsEventEvaluation.index()].state,
        TaskState::Stopped
    );
    assert_eq!(app.database().snapshot().active, 0);
}
#[tokio::test]
async fn draining_denies_operations_mutations_and_new_evaluation_and_claim() {
    let app = app("ops-life-fence.sqlite").await;
    let lifecycle = app.proxy_lifecycle();
    lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
    assert!(lifecycle.operations_control.is_stopped());
    assert!(app.operations_events().tick(&app).await.unwrap().delayed);
    let delivery = app.operations_delivery().tick().await;
    assert!(delivery.stopped);
    assert_eq!(delivery.started, 0);
    assert!(matches!(
        app.operations_settings()
            .save(&actor(UserOperation::SystemGovernance), settings(1, None))
            .await,
        Err(crate::service::operations::settings::OperationsSettingsError::StorageUnavailable)
    ));
    assert!(matches!(
        app.operations_events()
            .command(
                &actor(UserOperation::OperationsEventManage),
                EventCommand::Resend {
                    event_id: EventId::new(7).unwrap(),
                    expected_revision: 1,
                    reason: OperationsReason::ReceiverRepair
                }
            )
            .await,
        Err(crate::service::operations::events::OperationsEventsError::StorageUnavailable)
    ));
    assert_eq!(
        OperationsRepository::settings(app.database())
            .await
            .unwrap()
            .settings
            .revision
            .get(),
        1
    );
    app.shutdown_persistence().await;
}
#[tokio::test]
async fn operations_command_guard_remains_owned_after_waiter_cancellation_and_uses_one_deadline() {
    let lifecycle = Arc::new(AppLifecycle::new(
        Default::default(),
        ShutdownConfig::default(),
    ));
    let control = lifecycle.operations_control();
    let permit = control.admit_command().unwrap();
    let (release, wait) = tokio::sync::oneshot::channel::<()>();
    let (entered, started) = tokio::sync::oneshot::channel();
    let owner = tokio::spawn(async move {
        let _permit = permit;
        let _ = entered.send(());
        let _ = wait.await;
    });
    started.await.unwrap();
    let waiter = tokio::spawn({
        let control = control.clone();
        async move {
            control
                .drain_commands_until(tokio::time::Instant::now() + Duration::from_secs(30))
                .await
        }
    });
    waiter.abort();
    let _ = waiter.await;
    lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
    assert!(control.admit_command().is_none());
    let began = tokio::time::Instant::now();
    let deadline = began + Duration::from_millis(40);
    assert!(!control.drain_commands_until(deadline).await);
    assert!(began.elapsed() < Duration::from_secs(1));
    release.send(()).unwrap();
    owner.await.unwrap();
    assert!(
        control
            .drain_commands_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await
    );
}
#[tokio::test]
async fn actual_smtp_claim_is_canceled_and_joined_before_database_closure_with_a_restart_lease() {
    let app = app("ops-life-smtp.sqlite").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (connected, connection) = tokio::sync::oneshot::channel();
    let (closed, closure) = tokio::sync::oneshot::channel();
    let relay = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let _ = connected.send(());
        let result = stream.read_u8().await;
        assert!(
            result.is_err(),
            "no AUTH or mail can precede the TLS greeting"
        );
        let _ = closed.send(());
    });
    let revision = app
        .operations_settings()
        .save(
            &actor(UserOperation::SystemGovernance),
            settings(1, Some(port)),
        )
        .await
        .unwrap()
        .revision;
    let id = NotificationId::new(200).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    OperationsRepository::admit(
        app.database(),
        cyder_database::operations::NotificationRequest {
            id,
            key: NotificationDedupKey {
                subject: NotificationSubject::Test {},
                phase: NotificationPhase::Test,
                destination: NotificationDestination::Smtp {
                    recipient: OperationsMailbox::parse("first@example.invalid").unwrap(),
                },
                settings_revision: revision,
                sequence: NotificationSequence::new(1).unwrap(),
            },
        },
        now,
    )
    .await
    .unwrap();
    app.start_background_workers().await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), connection)
        .await
        .unwrap()
        .unwrap();
    let lifecycle = app.proxy_lifecycle();
    let request = lifecycle.register_proxy_request().unwrap();
    app.notify_external_shutdown();
    let shutdown = tokio::spawn({
        let app = app.clone();
        async move { app.shutdown_persistence().await }
    });
    tokio::time::timeout(Duration::from_secs(2), closure)
        .await
        .unwrap()
        .unwrap();
    let job = OperationsRepository::job(app.database(), id).await.unwrap();
    assert_eq!(job.state(), DeliveryState::Dispatching);
    assert_eq!(job.attempt_count(), 1);
    assert!(job.current_attempt().is_some());
    assert_eq!(
        OperationsRepository::attempts(app.database(), id)
            .await
            .unwrap()[0]
            .result,
        None
    );
    let current = app.operations_delivery().tick().await;
    assert!(current.stopped);
    assert_eq!(current.started, 0);
    assert!(
        !app.database().snapshot().shutting_down,
        "request grace keeps database available until descendant Join"
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        while lifecycle.task_supervision_snapshot().tasks[TaskId::OpsNotificationDelivery.index()]
            .state
            != TaskState::Stopped
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        !app.database().snapshot().shutting_down,
        "completed delivery Join precedes database closure"
    );
    drop(request);
    tokio::time::timeout(Duration::from_secs(3), shutdown)
        .await
        .unwrap()
        .unwrap();
    relay.await.unwrap();
    assert_eq!(
        lifecycle.task_supervision_snapshot().tasks[TaskId::OpsNotificationDelivery.index()].state,
        TaskState::Stopped
    );
    assert!(app.database().snapshot().shutting_down);
    assert_eq!(app.database().snapshot().active, 0);
}
#[tokio::test]
async fn database_failure_degrades_operations_without_publishing_an_evidence_critical_fault() {
    let app = app("ops-life-failure.sqlite").await;
    app.start_background_workers().await.unwrap();
    app.database().close_and_drain().await;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let task =
                app.task_supervision_snapshot().tasks[TaskId::OpsNotificationDelivery.index()];
            if task.state == TaskState::Degraded {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        app.proxy_lifecycle()
            .subscribe_critical_fault()
            .borrow()
            .is_none()
    );
    assert_eq!(
        app.task_supervision_snapshot().tasks[TaskId::OpsNotificationDelivery.index()].policy,
        TaskPolicy::Degradable
    );
    app.shutdown_persistence().await;
}

#[tokio::test]
async fn draining_budget_retains_an_actual_backend_read_until_cleanup_finishes() {
    use cyder_database::operations::{OperationsEvidenceRepository, OperationsReadBudget};
    let app = app("ops-life-db-owner.sqlite").await;
    let lifecycle = app.proxy_lifecycle();
    let budget =
        OperationsReadBudget::default().with_stop_flag(lifecycle.operations_control().stop_flag());
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let read = tokio::spawn({
        let runtime = Arc::clone(app.database());
        let budget = budget.clone();
        let started = started.clone();
        let release = release.clone();
        async move {
            OperationsEvidenceRepository::read_ownership_probe(&runtime, budget, started, release)
                .await
        }
    });
    started.notified().await;
    lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
    assert!(budget.expired());
    assert!(budget.has_active_reads());
    release.notify_one();
    assert!(read.await.unwrap().is_err());
    assert!(!budget.has_active_reads());
    app.shutdown_persistence().await;
}

#[test]
fn delivery_owner_recovers_on_healthy_idle_and_remote_rejection_is_completed_work() {
    use crate::service::operations::delivery::DeliveryTickReceipt;
    let previous = DeliveryTickReceipt {
        storage_failures: 2,
        delivery_failures: 3,
        completed: 4,
        ..Default::default()
    };
    let idle = DeliveryTickReceipt {
        healthy_idle: true,
        ..previous
    };
    assert!(matches!(
        workers::delivery_tick_outcome(&idle, &previous),
        TaskTickOutcome::Succeeded
    ));
    let rejected = DeliveryTickReceipt {
        delivery_failures: 4,
        completed: 5,
        ..previous
    };
    assert!(matches!(
        workers::delivery_tick_outcome(&rejected, &previous),
        TaskTickOutcome::Succeeded
    ));
    let unavailable = DeliveryTickReceipt {
        storage_failures: 3,
        ..idle
    };
    assert!(matches!(
        workers::delivery_tick_outcome(&unavailable, &previous),
        TaskTickOutcome::Failed
    ));
    let busy = DeliveryTickReceipt {
        busy: true,
        ..Default::default()
    };
    assert!(matches!(
        workers::delivery_tick_outcome(&busy, &previous),
        TaskTickOutcome::Neutral
    ));
    let in_progress = DeliveryTickReceipt {
        active: 1,
        ..previous
    };
    assert!(matches!(
        workers::delivery_tick_outcome(&in_progress, &previous),
        TaskTickOutcome::Neutral
    ));
}
