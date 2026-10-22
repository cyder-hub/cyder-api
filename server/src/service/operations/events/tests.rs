use super::*;
use crate::service::operations::{
    evaluation::EvaluatedRule,
    tests::{actor, database, postgres_database},
};
use cyder_database::TestDatabase;
use cyder_domain::user::UserRole;

fn service(db: &TestDatabase) -> OperationsEventsService {
    OperationsEventsService::new(
        db.runtime(),
        Arc::new(OperationAuditService::new(db.runtime())),
    )
}
fn config() -> RuleConfig {
    RuleConfig::default_for(
        RuleKind::OwnerFailure,
        EventScope::Owner {
            owner: OperationsOwner::DatabaseRuntime,
        },
    )
    .unwrap()
}
fn batch(
    now: i64,
    verdict: RuleVerdict,
    observation: ObservationState,
    trigger: i64,
    recovery: i64,
) -> EvaluationBatch {
    EvaluationBatch {
        revision: Some(SettingsRevision::new(1).unwrap()),
        rules: vec![EvaluatedRule {
            config: config(),
            evaluation: RuleEvaluation {
                verdict,
                observation,
                trigger_hold_ms: trigger,
                recovery_hold_ms: recovery,
                permanent_gap: false,
            },
            evidence: EventEvidence {
                affected_count: u64::from(verdict == RuleVerdict::Fault),
                window_start_ms: now,
                window_end_ms: now,
                sample_requests: vec![],
            },
        }],
        closed_by_configuration: vec![],
        reset_holds: false,
        delayed: false,
        due: true,
        retained_consumed: true,
        started_at_ms: now,
        evaluated_at_ms: now,
        budget: OperationsReadBudget::default(),
    }
}
async fn consume(service: &OperationsEventsService, batch: EvaluationBatch) -> EventsTickReceipt {
    service
        .consume_owned(&mut *service.state.lock().await, batch, vec![])
        .await
        .unwrap()
}
async fn head(db: &TestDatabase) -> OperationsEventHead {
    OperationsRepository::active_event(&db.runtime(), config().key())
        .await
        .unwrap()
        .unwrap()
}
async fn event_lifecycle(db: TestDatabase) {
    let service = service(&db);
    assert_eq!(
        consume(
            &service,
            batch(
                0,
                RuleVerdict::Fault,
                ObservationState::Fresh,
                120_000,
                120_000
            )
        )
        .await
        .activated,
        0
    );
    for now in [30_000, 60_000, 90_000] {
        consume(
            &service,
            batch(
                now,
                RuleVerdict::Fault,
                ObservationState::Fresh,
                120_000,
                120_000,
            ),
        )
        .await;
    }
    assert_eq!(
        consume(
            &service,
            batch(
                120_000,
                RuleVerdict::Fault,
                ObservationState::Fresh,
                120_000,
                120_000
            )
        )
        .await
        .activated,
        1
    );
    let first = head(&db).await;
    assert_eq!(first.next_notification_sequence.get(), 2);
    consume(
        &service,
        batch(
            150_000,
            RuleVerdict::Fault,
            ObservationState::Fresh,
            120_000,
            120_000,
        ),
    )
    .await;
    let merged = head(&db).await;
    assert_eq!(merged.stored.event.id(), first.stored.event.id());
    assert_eq!(merged.stored.event.occurrences(), 2);
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        0,
        "unconfigured admission remains a durable suppression"
    );
    // No samples and unknown observations never recover an existing incident.
    for observation in [
        ObservationState::NoSamples,
        ObservationState::Building,
        ObservationState::Unavailable,
    ] {
        consume(
            &service,
            batch(180_000, RuleVerdict::Healthy, observation, 0, 0),
        )
        .await;
        assert_eq!(
            head(&db).await.stored.event.lifecycle(),
            EventLifecycle::Active
        );
    }
    consume(
        &service,
        batch(
            210_000,
            RuleVerdict::Healthy,
            ObservationState::Fresh,
            0,
            120_000,
        ),
    )
    .await;
    consume(
        &service,
        batch(
            240_000,
            RuleVerdict::Healthy,
            ObservationState::Fresh,
            0,
            120_000,
        ),
    )
    .await;
    // A new process must not inherit the old healthy hold.
    let restarted = super::OperationsEventsService::new(
        db.runtime(),
        Arc::new(OperationAuditService::new(db.runtime())),
    );
    assert_eq!(
        consume(
            &restarted,
            batch(
                270_000,
                RuleVerdict::Healthy,
                ObservationState::Fresh,
                0,
                120_000
            )
        )
        .await
        .recovered,
        0
    );
    for now in [300_000, 330_000, 360_000] {
        assert_eq!(
            consume(
                &restarted,
                batch(
                    now,
                    RuleVerdict::Healthy,
                    ObservationState::Fresh,
                    0,
                    120_000
                )
            )
            .await
            .recovered,
            0
        );
    }
    assert_eq!(
        consume(
            &restarted,
            batch(
                390_000,
                RuleVerdict::Healthy,
                ObservationState::Fresh,
                0,
                120_000
            )
        )
        .await
        .recovered,
        1
    );
    let recovered = OperationsRepository::event_head(&db.runtime(), first.stored.event.id())
        .await
        .unwrap();
    assert_eq!(recovered.stored.event.version().get(), 2);
    assert_eq!(
        recovered.stored.event.lifecycle(),
        EventLifecycle::Recovered
    );
    assert!(
        OperationsRepository::active_event(&db.runtime(), config().key())
            .await
            .unwrap()
            .is_none()
    );
    // New fault is a new event; rule closure cancels it without recovery.
    let activated = consume(
        &restarted,
        batch(420_000, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    assert_eq!(activated.activated, 1);
    let second = head(&db).await;
    assert_ne!(second.stored.event.id(), first.stored.event.id());
    let mut closing = batch(450_000, RuleVerdict::Fault, ObservationState::Fresh, 0, 0);
    closing.rules.clear();
    closing.closed_by_configuration.push(config().key());
    assert_eq!(
        consume(&restarted, closing).await.closed_by_configuration,
        1
    );
    assert_eq!(
        OperationsRepository::event(&db.runtime(), second.stored.event.id())
            .await
            .unwrap()
            .event
            .lifecycle(),
        EventLifecycle::ClosedByConfiguration
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_merges_incidents_and_rebuilds_recovery_hold_after_restart() {
    event_lifecycle(database("events_lifecycle").await).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres_merges_incidents_and_rebuilds_recovery_hold_after_restart() {
    event_lifecycle(postgres_database().await).await;
}

async fn commands(db: TestDatabase) {
    let service = service(&db);
    consume(
        &service,
        batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    let first = head(&db).await;
    crate::service::operations::tests::service(&db, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f").save(
        &actor(UserRole::Admin, UserOperation::SystemGovernance),
        serde_json::from_value(serde_json::json!({"expected_revision":1,"webhook_enabled":true,"smtp":null,"rules":[],"webhook_url":{"action":"REPLACE","value":"https://ops.example.invalid/hook"},"webhook_signing_key":{"action":"REPLACE","value":"01234567890123456789012345678901"}})).unwrap(),
    ).await.unwrap();
    let manager = actor(UserRole::Manager, UserOperation::OperationsEventManage);
    let admin = actor(UserRole::Admin, UserOperation::OperationsEventManage);
    let wrong = actor(UserRole::Manager, UserOperation::OperationsRead);
    assert!(
        VerifiedOperationActor::from_verified_identity(
            cyder_domain::user::UserIdentity::try_new(7, "ordinary_user").unwrap(),
            UserRole::User,
            UserOperation::OperationsEventManage,
        )
        .is_err()
    );
    let id = first.stored.event.id();
    let now = chrono::Utc::now().timestamp_millis();
    let command = EventCommand::Silence {
        event_id: id,
        expected_revision: 1,
        until_ms: now + MAX_SILENCE_MS + 60_000,
        reason: OperationsReason::Investigation,
    };
    assert!(matches!(
        service.command(&wrong, command.clone()).await,
        Err(OperationsEventsError::Forbidden)
    ));
    assert!(matches!(
        service.command(&manager, command).await,
        Err(OperationsEventsError::InvalidInput)
    ));
    let command = EventCommand::Silence {
        event_id: id,
        expected_revision: 1,
        until_ms: now + 60_000,
        reason: OperationsReason::Investigation,
    };
    let (left, right) = tokio::join!(
        service.command(&manager, command.clone()),
        service.command(&admin, command.clone())
    );
    assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
    assert!(
        matches!(left, Err(OperationsEventsError::Conflict))
            || matches!(right, Err(OperationsEventsError::Conflict))
    );
    assert!(matches!(
        service.command(&manager, command).await,
        Err(OperationsEventsError::Conflict)
    ));
    let resend = service
        .command(
            &manager,
            EventCommand::Resend {
                event_id: id,
                expected_revision: 2,
                reason: OperationsReason::ReceiverRepair,
            },
        )
        .await
        .unwrap();
    assert_eq!(resend.sequence.unwrap().get(), 2);
    assert_eq!(resend.admissions.len(), 1);
    assert_eq!(
        resend.admissions[0].1,
        AdmissionDecision::Suppressed(SuppressionReason::Silenced)
    );
    assert!(manager.command_started());
    let unsilenced = service
        .command(
            &admin,
            EventCommand::Unsilence {
                event_id: id,
                expected_revision: 3,
            },
        )
        .await
        .unwrap();
    assert!(unsilenced.event.silence_state().is_none());
    let missing = EventCommand::Resend {
        event_id: EventId::new(1).unwrap(),
        expected_revision: 1,
        reason: OperationsReason::Investigation,
    };
    assert!(matches!(
        service.command(&manager, missing).await,
        Err(OperationsEventsError::NotFound)
    ));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_commands_enforce_role_silence_limit_and_concurrent_cas() {
    commands(database("events_commands").await).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres_commands_enforce_role_silence_limit_and_concurrent_cas() {
    commands(postgres_database().await).await;
}

#[test]
fn event_commands_cannot_choose_destination_body_or_recovery() {
    let value = serde_json::json!({"action":"RESEND","event_id":1,"expected_revision":1,"reason":"INVESTIGATION"});
    assert!(serde_json::from_value::<EventCommand>(value.clone()).is_ok());
    for field in ["url", "recipient", "body", "bypass_silence"] {
        let mut forged = value.clone();
        forged[field] = serde_json::json!("injected");
        assert!(serde_json::from_value::<EventCommand>(forged).is_err());
    }
    assert!(
        serde_json::from_value::<EventCommand>(
            serde_json::json!({"action":"RECOVER","event_id":1,"expected_revision":1})
        )
        .is_err()
    );
}
#[test]
fn hold_cache_is_bounded_and_eviction_discards_elapsed_credit() {
    let mut state = EventsState::default();
    for id in 1..=501 {
        let key = RuleConfig::default_for(
            RuleKind::CredentialAuthentication,
            EventScope::Credential { credential_id: id },
        )
        .unwrap()
        .key();
        state.entry(key, id).active_id = Some(EventId::new(id).unwrap());
    }
    assert_eq!(state.holds.len(), 500);
    let first = RuleConfig::default_for(
        RuleKind::CredentialAuthentication,
        EventScope::Credential { credential_id: 1 },
    )
    .unwrap()
    .key();
    assert!(state.entry(first, 502).active_id.is_none());
    assert_eq!(state.holds.len(), 500);
}

async fn configure_webhook(db: &TestDatabase) {
    crate::service::operations::tests::service(db, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f").save(
        &actor(UserRole::Admin, UserOperation::SystemGovernance),
        serde_json::from_value(serde_json::json!({"expected_revision":1,"webhook_enabled":true,"smtp":null,"rules":[],"webhook_url":{"action":"REPLACE","value":"https://ops.example.invalid/hook"},"webhook_signing_key":{"action":"REPLACE","value":"01234567890123456789012345678901"}})).unwrap(),
    ).await.unwrap();
}
async fn silenced_recovery(db: TestDatabase) {
    configure_webhook(&db).await;
    let service = service(&db);
    let revised = |now, verdict| {
        let mut b = batch(now, verdict, ObservationState::Fresh, 0, 0);
        b.revision = Some(SettingsRevision::new(2).unwrap());
        b
    };
    consume(&service, revised(0, RuleVerdict::Fault)).await;
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        1
    );
    let first = head(&db).await;
    let manager = actor(UserRole::Manager, UserOperation::OperationsEventManage);
    let now = chrono::Utc::now().timestamp_millis();
    service
        .command(
            &manager,
            EventCommand::Silence {
                event_id: first.stored.event.id(),
                expected_revision: 1,
                until_ms: now + 60_000,
                reason: OperationsReason::PlannedMaintenance,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        consume(&service, revised(30_000, RuleVerdict::Healthy))
            .await
            .recovered,
        1
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        0,
        "old unsent fault canceled, silenced recovery not queued"
    );
    let stored = OperationsRepository::event_head(&db.runtime(), first.stored.event.id())
        .await
        .unwrap();
    assert_eq!(stored.stored.event.lifecycle(), EventLifecycle::Recovered);
    assert!(matches!(
        service
            .command(
                &manager,
                EventCommand::Unsilence {
                    event_id: first.stored.event.id(),
                    expected_revision: stored.stored.row_revision
                }
            )
            .await,
        Err(OperationsEventsError::InvalidInput)
    ));
    let resend = service
        .command(
            &manager,
            EventCommand::Resend {
                event_id: first.stored.event.id(),
                expected_revision: stored.stored.row_revision,
                reason: OperationsReason::Investigation,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        resend.admissions[0].1,
        AdmissionDecision::Suppressed(SuppressionReason::Silenced)
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        0
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_recovery_during_silence_cancels_old_fault_without_replaying_pair() {
    silenced_recovery(database("events_silenced_recovery").await).await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_database_refactor_phase2_test"]
async fn postgres_recovery_during_silence_cancels_old_fault_without_replaying_pair() {
    silenced_recovery(postgres_database().await).await;
}

#[tokio::test]
async fn canceled_command_keeps_owned_write_and_audit_until_commit() {
    let db = database("events_cancel").await;
    let service = service(&db);
    consume(
        &service,
        batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    let id = head(&db).await.stored.event.id();
    let mut lock =
        cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap();
    lock.batch_execute("BEGIN IMMEDIATE;").unwrap();
    let manager = actor(UserRole::Manager, UserOperation::OperationsEventManage);
    let owned_actor = manager.clone();
    let owned_service = service.clone();
    let command = EventCommand::Silence {
        event_id: id,
        expected_revision: 1,
        until_ms: chrono::Utc::now().timestamp_millis() + 60_000,
        reason: OperationsReason::Investigation,
    };
    let caller = tokio::spawn(async move { owned_service.command(&owned_actor, command).await });
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while !manager.command_started() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    lock.batch_execute("ROLLBACK;").unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let stored = OperationsRepository::event(&db.runtime(), id)
                .await
                .unwrap();
            if stored.row_revision == 2 {
                assert!(stored.event.silence_state().is_some());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap();
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn failed_audit_insert_rolls_back_silence_and_command_can_retry() {
    let db = database("events_atomic_audit").await;
    let service = service(&db);
    consume(
        &service,
        batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    let before = head(&db).await;
    db.execute_batch("CREATE TRIGGER events_test_reject_audit BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'test audit failure'); END;").await.unwrap();
    let manager = actor(UserRole::Manager, UserOperation::OperationsEventManage);
    let command = EventCommand::Silence {
        event_id: before.stored.event.id(),
        expected_revision: 1,
        until_ms: chrono::Utc::now().timestamp_millis() + 60_000,
        reason: OperationsReason::ReceiverRepair,
    };
    assert!(matches!(
        service.command(&manager, command.clone()).await,
        Err(OperationsEventsError::StorageUnavailable)
    ));
    assert_eq!(head(&db).await.stored, before.stored);
    db.execute_batch("DROP TRIGGER events_test_reject_audit;")
        .await
        .unwrap();
    assert_eq!(
        service
            .command(&manager, command)
            .await
            .unwrap()
            .row_revision,
        2
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn stale_settings_and_expired_batch_cannot_mutate_incidents() {
    let db = database("events_stale_batch").await;
    let service = service(&db);
    let mut stale = batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0);
    stale.revision = Some(SettingsRevision::new(2).unwrap());
    assert!(consume(&service, stale).await.delayed);
    assert!(
        OperationsRepository::active_event(&db.runtime(), config().key())
            .await
            .unwrap()
            .is_none()
    );
    let expired = batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0);
    expired.budget.cancel();
    assert!(
        service
            .consume_owned(&mut *service.state.lock().await, expired, vec![])
            .await
            .is_err()
    );
    assert!(
        OperationsRepository::active_event(&db.runtime(), config().key())
            .await
            .unwrap()
            .is_none()
    );
    consume(
        &service,
        batch(0, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    consume(
        &service,
        batch(1_800_000, RuleVerdict::Fault, ObservationState::Fresh, 0, 0),
    )
    .await;
    assert_eq!(
        head(&db).await.next_notification_sequence.get(),
        3,
        "exact 30-minute repeat uses durable sequence"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn real_app_state_composes_events_and_evaluation_without_new_worker() {
    let db = crate::service::metrics::current_test_database("events_appstate").await;
    let app = crate::service::app_state::create_test_app_state(db).await;
    let now = chrono::Utc::now().timestamp_millis();
    let mut expected = std::collections::HashSet::new();
    for category in [
        CostGapKind::MissingPrice,
        CostGapKind::UnknownUsage,
        CostGapKind::PendingSettlement,
    ] {
        let snapshot = OperationsEvidenceRepository::cost_snapshot_with_budget(
            app.database(),
            category,
            now,
            OperationsReadBudget::default(),
        )
        .await
        .unwrap();
        let config =
            RuleConfig::default_for(RuleKind::CostCompleteness, EventScope::CostGap { category })
                .unwrap();
        let verdict = config
            .evaluate(
                RuleObservation::Cost {
                    unresolved_requests: snapshot.count,
                    oldest_unresolved_ms: snapshot.oldest_ms,
                    current_scan_complete: true,
                },
                now,
            )
            .unwrap();
        if verdict.verdict == RuleVerdict::Fault {
            expected.insert(config.key());
        }
    }
    assert_eq!(
        expected.len(),
        3,
        "fixture intentionally contains three real historical cost gap categories"
    );
    let receipt = app.operations_events().tick(&app).await.unwrap();
    assert_eq!(receipt.activated, expected.len());
    let active = OperationsRepository::active_page_with_budget(
        app.database(),
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        active
            .iter()
            .map(|h| h.stored.event.key())
            .collect::<std::collections::HashSet<_>>(),
        expected
    );
    assert!(
        active
            .iter()
            .all(|h| h.stored.event.evidence().affected_count > 0)
    );
    assert_eq!(
        app.task_supervision_snapshot().tasks.len(),
        crate::service::lifecycle::TASK_COUNT
    );
    assert!(receipt.evaluated > 0);
    let next = app.operations_events().tick(&app).await.unwrap();
    assert!(next.evaluated > 0);
    assert_eq!(next.activated, 0);
    assert_eq!(next.recovered, 0);
    app.shutdown_persistence().await;
    app.database().close_and_drain().await;
}

#[tokio::test]
async fn metrics_queue_publication_uses_remaining_budget_and_scrapes_do_not_query_database() {
    use crate::service::metrics::process::{ProcessMetrics, PrometheusExporter};
    use std::time::Duration;
    let db = database("operations-metrics-queue-budget").await;
    let service = service(&db);
    let metrics = Arc::new(ProcessMetrics::new(true));
    service.control.bind_metrics(Arc::clone(&metrics));
    let exporter = PrometheusExporter::from_process_metrics(&metrics).unwrap();
    service.state.lock().await.last_budget = Some(OperationsReadBudget::default());
    service.publish_queue_metrics().await;
    let before = db.runtime().snapshot();
    let body = exporter.encode().unwrap();
    assert!(body.contains("cyder_api_operations_notification_queue_snapshot_known 1"));
    assert!(body.contains("cyder_api_operations_notification_queue_pending 0"));
    let after = db.runtime().snapshot();
    assert_eq!(before.active, after.active);
    assert_eq!(before.waiting, after.waiting);
    service.state.lock().await.last_budget = Some(OperationsReadBudget::new(Duration::ZERO));
    service.publish_queue_metrics().await;
    assert!(
        exporter
            .encode()
            .unwrap()
            .contains("cyder_api_operations_notification_queue_snapshot_known 0")
    );
    assert!(
        service
            .state
            .lock()
            .await
            .last_budget
            .as_ref()
            .unwrap()
            .expired(),
        "publication must not allocate a fresh budget"
    );
    service.control.request_stop();
    service.publish_queue_metrics().await;
    assert_eq!(db.runtime().snapshot().active, 0);
    db.runtime().close_and_drain().await;
}
