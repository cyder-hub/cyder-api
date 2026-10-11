use cyder_database::{
    TestDatabase, operations::*, runtime::DatabaseBackendKind, startup::StartupDatabaseConnection,
};
use cyder_domain::{
    channel::ChannelApiId,
    credit::AccountCurrency,
    enums::{ActualResponseMode, RequestOperation},
    operation_audit::*,
    operations::*,
    user::{UserIdentity, UserRole},
};
use std::time::Duration;
#[path = "fixtures/operations_statistics/mod.rs"]
mod previous;
use previous::baseline::accounting::snapshot::{finance, rows};

fn start(db: &TestDatabase) {
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            Duration::from_secs(5),
            db.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    db.refresh_statistics_schema_boundary();
}

async fn startup_secret_payload_cas(db: &TestDatabase) {
    use cyder_database::startup::with_startup_secret_transaction;
    start(db);
    let configured = configure(db).await;
    let saved_payload = rows(
        db,
        "SELECT secrets_payload AS value FROM operations_notification_settings WHERE id=1",
    );
    let payload = serde_json::to_string_pretty(
        &serde_json::from_str::<serde_json::Value>(&saved_payload[0]).unwrap(),
    )
    .unwrap();
    db.execute_batch(format!(
        "UPDATE operations_notification_settings SET secrets_payload='{}' WHERE id=1;",
        payload.replace('\'', "''")
    ))
    .await
    .unwrap();
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .unwrap();
    with_startup_secret_transaction::<_, cyder_database::error::PersistenceError>(
        &mut startup,
        |transaction| {
            let expected = transaction.load_notification_secrets()?;
            let mut replacement = expected.secrets.clone();
            replacement.webhook_url = Some(cyder_database::StoredSecretEnvelope::new(
                vec![9; 32],
                vec![10; 24],
                1,
                "b".repeat(64),
            ));
            assert_eq!(
                transaction.rotate_notification_secrets(&expected, &replacement)?,
                1
            );
            assert_eq!(
                transaction.rotate_notification_secrets(&expected, &replacement)?,
                0,
                "stale startup payload must lose the compare-and-swap"
            );
            Ok(())
        },
    )
    .unwrap();
    let after = OperationsRepository::settings(&db.runtime()).await.unwrap();
    assert_eq!(after.settings, configured.settings);
    assert_eq!(after.updated_at_ms, configured.updated_at_ms);
    assert_ne!(after.secrets, configured.secrets);
    drop(startup);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_startup_secret_cas_accepts_noncanonical_json_and_rejects_stale_payload() {
    startup_secret_payload_cas(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_startup_secret_cas_accepts_noncanonical_json_and_rejects_stale_payload() {
    startup_secret_payload_cas(&database(true).await).await;
}

async fn source_cursor_and_unresolved_history(db: &TestDatabase) {
    use cyder_database::statistics::StatisticsRepository;
    previous::install_21(db).await;
    start(db);
    let before = finance(db);
    let end_ms = rows(
        db,
        "SELECT CAST(MAX(received_at+total_duration_ms)+1 AS TEXT) AS value FROM request_record",
    )[0]
    .parse::<i64>()
    .unwrap();
    let start_ms = end_ms.saturating_sub(86_400_000).max(0);
    let expected = rows(
        db,
        &format!(
            "SELECT CAST(record_id AS TEXT) AS value FROM request_record WHERE (received_at+total_duration_ms)>={start_ms} AND (received_at+total_duration_ms)<{end_ms} ORDER BY (received_at+total_duration_ms),record_id"
        ),
    );
    let first = OperationsEvidenceRepository::terminals(
        &db.runtime(),
        OperationsTerminalQuery {
            start_ms,
            end_ms,
            after: None,
            limit: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(first.observation, ObservationState::Building);
    assert!(first.next.is_some());
    assert!(
        OperationsEvidenceRepository::terminals(
            &db.runtime(),
            OperationsTerminalQuery {
                start_ms,
                end_ms,
                after: None,
                limit: 501
            }
        )
        .await
        .is_err()
    );
    let mut cursor = None;
    let mut actual = Vec::new();
    loop {
        let page = OperationsEvidenceRepository::terminals(
            &db.runtime(),
            OperationsTerminalQuery {
                start_ms,
                end_ms,
                after: cursor,
                limit: 1,
            },
        )
        .await
        .unwrap();
        assert!(page.facts.len() <= 1);
        for fact in page.facts {
            actual.push(fact.cursor.record_id.to_string());
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        actual, expected,
        "every durable terminal appears once under a stable cursor"
    );
    for id in &expected {
        StatisticsRepository::ingest_request_participation(
            &db.runtime(),
            id.parse().unwrap(),
            end_ms,
        )
        .await
        .unwrap();
    }
    db.execute_batch("UPDATE statistics_rebuild_state SET status='COMPLETED' WHERE id=1")
        .await
        .unwrap();
    assert_eq!(
        OperationsEvidenceRepository::terminals(
            &db.runtime(),
            OperationsTerminalQuery {
                start_ms,
                end_ms,
                after: None,
                limit: 500
            }
        )
        .await
        .unwrap()
        .observation,
        ObservationState::Fresh
    );
    let oldest = OperationsEvidenceRepository::unresolved_cost(
        &db.runtime(),
        OperationsCostQuery {
            category: CostGapKind::MissingPrice,
            after_id: 0,
            now_ms: end_ms + 30 * 86_400_000,
            limit: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        oldest.facts.len(),
        1,
        "historical missing prices remain unresolved after a month"
    );
    assert!(oldest.facts[0].observed_at_ms < end_ms);
    let later = OperationsEvidenceRepository::unresolved_cost(
        &db.runtime(),
        OperationsCostQuery {
            category: CostGapKind::MissingPrice,
            after_id: 0,
            now_ms: end_ms + 90 * 86_400_000,
            limit: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        oldest.facts, later.facts,
        "rolling the observation clock cannot resolve a retained gap"
    );
    let gaps = OperationsEvidenceRepository::unresolved_cost(
        &db.runtime(),
        OperationsCostQuery {
            category: CostGapKind::MissingPrice,
            after_id: 0,
            now_ms: end_ms + 90 * 86_400_000,
            limit: 500,
        },
    )
    .await
    .unwrap();
    assert!(
        gaps.facts
            .windows(2)
            .all(|pair| pair[0].record_id < pair[1].record_id)
    );
    let settings = OperationsEvidenceRepository::settings_with_budget(
        &db.runtime(),
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert_eq!(settings, NotificationSettings::default());
    let now_ms = end_ms + 90 * 86_400_000;
    for category in [
        CostGapKind::MissingPrice,
        CostGapKind::UnknownUsage,
        CostGapKind::MissingFx,
        CostGapKind::PendingSettlement,
        CostGapKind::PendingProjection,
    ] {
        let page = OperationsEvidenceRepository::unresolved_cost(
            &db.runtime(),
            OperationsCostQuery {
                category,
                after_id: 0,
                now_ms,
                limit: 500,
            },
        )
        .await
        .unwrap();
        assert!(page.next.is_none());
        let snapshot = OperationsEvidenceRepository::cost_snapshot_with_budget(
            &db.runtime(),
            category,
            now_ms,
            OperationsReadBudget::default(),
        )
        .await
        .unwrap();
        assert_eq!(snapshot.count, page.facts.len() as u64);
        assert_eq!(
            snapshot.oldest_ms,
            page.facts.iter().map(|fact| fact.observed_at_ms).min()
        );
        assert_eq!(
            snapshot.samples,
            page.facts.into_iter().take(3).collect::<Vec<_>>()
        );
    }
    assert_eq!(
        finance(db),
        before,
        "evaluation reads and derived marker work never alter financial/source facts"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_evaluation_source_cursor_and_old_unresolved_cost() {
    source_cursor_and_unresolved_history(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_evaluation_source_cursor_and_old_unresolved_cost() {
    source_cursor_and_unresolved_history(&database(true).await).await;
}

async fn quality_projection_and_receive_cursor(db: &TestDatabase) {
    use cyder_database::{statistics::StatisticsRepository, terminal_v20::TerminalStoreV20};
    use cyder_domain::{enums::RequestRecordStatus, statistics::quality::quality_histogram_bucket};
    use std::collections::BTreeMap;

    let (_, sources) = previous::install_21(db).await;
    start(db);
    db.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2);").await.unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let scheduled = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    for id in 4200..4220 {
        let mut graph = previous::transition::v19::mixed_input(db, mixed, scheduled, id).await;
        graph.actual_response_mode = ActualResponseMode::NonStreaming.as_str().into();
        graph.total_duration_ms = 61_000 + (id - 4200) * 100;
        TerminalStoreV20::persist(&db.runtime(), previous::native(graph, db))
            .await
            .unwrap();
    }
    let before = finance(db);
    let received = rows(
        db,
        "SELECT CAST(received_at AS TEXT) AS value FROM request_record WHERE record_id=4200",
    )[0]
    .parse::<i64>()
    .unwrap();
    let start_ms = received.div_euclid(60_000) * 60_000;
    let end_ms = start_ms + 60_000;
    let query = OperationsTerminalQuery {
        start_ms,
        end_ms,
        after: None,
        limit: 500,
    };
    let terminals = OperationsEvidenceRepository::received_terminals_with_budget(
        &db.runtime(),
        query,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert_eq!(terminals.observation, ObservationState::Building);
    let sample = terminals
        .facts
        .iter()
        .find(|fact| fact.cursor.record_id == 4200)
        .unwrap();
    assert_eq!(sample.cursor.at_ms, sample.received_at_ms);
    assert!(
        sample.completed_at_ms >= end_ms,
        "projection membership follows receipt, even when completion is outside the minute"
    );
    let scope = EventScope::Service {
        provider_id: sample.provider_id.unwrap(),
        channel_api: sample.channel_api.unwrap(),
        operation: sample.operation,
        response_mode: sample.response_mode.unwrap(),
    };
    let mut expected_histogram = BTreeMap::<i64, u64>::new();
    for fact in &terminals.facts {
        StatisticsRepository::ingest_request_participation(
            &db.runtime(),
            fact.cursor.record_id,
            end_ms + 90_000,
        )
        .await
        .unwrap();
        let same_scope = fact.provider_id == sample.provider_id
            && fact.channel_api == sample.channel_api
            && fact.operation == sample.operation
            && fact.response_mode == sample.response_mode;
        if same_scope && fact.dispatched && fact.status == RequestRecordStatus::Success {
            *expected_histogram
                .entry(i64::from(quality_histogram_bucket(fact.total_duration_ms)))
                .or_default() += 1;
        }
    }
    assert!(expected_histogram.values().sum::<u64>() >= 20);
    db.execute_batch("UPDATE statistics_rebuild_state SET status='COMPLETED' WHERE id=1")
        .await
        .unwrap();
    let expected_ids = rows(
        db,
        &format!(
            "SELECT CAST(record_id AS TEXT) AS value FROM request_record WHERE received_at>={start_ms} AND received_at<{end_ms} ORDER BY received_at,record_id"
        ),
    );
    let mut actual_ids = vec![];
    let mut after = None;
    loop {
        let page = OperationsEvidenceRepository::received_terminals_with_budget(
            &db.runtime(),
            OperationsTerminalQuery {
                after,
                limit: 1,
                ..query
            },
            OperationsReadBudget::default(),
        )
        .await
        .unwrap();
        assert_eq!(page.observation, ObservationState::Fresh);
        actual_ids.extend(
            page.facts
                .iter()
                .map(|fact| fact.cursor.record_id.to_string()),
        );
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(
        actual_ids, expected_ids,
        "receipt-time ties retain every real durable identity once"
    );

    let mut histogram = BTreeMap::<i64, u64>::new();
    let mut counts = BTreeMap::<String, (u64, u64)>::new();
    let mut cursor = None;
    let mut coverage = None;
    loop {
        let page = OperationsEvidenceRepository::quality_with_budget(
            &db.runtime(),
            OperationsQualityQuery {
                scope,
                start_ms,
                end_ms,
                after: cursor,
                limit: 1,
            },
            OperationsReadBudget::default(),
        )
        .await
        .unwrap();
        assert_eq!(page.observation, ObservationState::Fresh);
        assert!(page.rows.len() <= 1);
        assert_eq!(page.coverage.source_count, expected_ids.len() as i64);
        assert_eq!(
            page.coverage.scope_success_count,
            expected_histogram.values().sum::<u64>() as i64
        );
        if let Some(previous) = coverage {
            assert_eq!(
                page.coverage, previous,
                "all real projection pages cover the same source generation"
            );
        }
        coverage = Some(page.coverage);
        for row in page.rows {
            assert_eq!(row.definition_version, Some(1));
            assert_eq!(row.histogram_version, Some(1));
            let expected = row.expected_samples.unwrap() as u64;
            let actual = row.bucket_samples.unwrap() as u64;
            let key_counts = counts.entry(row.row_key).or_insert((expected, 0));
            assert_eq!(key_counts.0, expected);
            key_counts.1 += actual;
            *histogram.entry(row.bucket_id.unwrap()).or_default() += actual;
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(
        histogram, expected_histogram,
        "the real REQUEST projection agrees with receipt-window source facts, without physical fanout"
    );
    assert!(counts.values().all(|(expected, actual)| expected == actual));
    let query = OperationsQualityQuery {
        scope,
        start_ms,
        end_ms,
        after: None,
        limit: 500,
    };
    assert!(
        OperationsEvidenceRepository::quality_with_budget(
            &db.runtime(),
            OperationsQualityQuery {
                start_ms: start_ms + 1,
                ..query.clone()
            },
            OperationsReadBudget::default(),
        )
        .await
        .is_err(),
        "partial minutes must use actual terminal edges"
    );
    db.execute_batch("UPDATE statistics_rebuild_state SET status='RUNNING' WHERE id=1")
        .await
        .unwrap();
    assert_eq!(
        OperationsEvidenceRepository::quality_with_budget(
            &db.runtime(),
            query.clone(),
            OperationsReadBudget::default(),
        )
        .await
        .unwrap()
        .observation,
        ObservationState::Building
    );
    db.execute_batch("UPDATE statistics_rebuild_state SET status='COMPLETED' WHERE id=1; UPDATE statistics_ingest_state SET status='PENDING' WHERE request_record_id=4200 AND family='REQUEST' AND amount_kind='NONE';").await.unwrap();
    assert_eq!(
        OperationsEvidenceRepository::quality_with_budget(
            &db.runtime(),
            query.clone(),
            OperationsReadBudget::default(),
        )
        .await
        .unwrap()
        .observation,
        ObservationState::Unavailable
    );
    db.execute_batch("UPDATE statistics_ingest_state SET status='INGESTED' WHERE request_record_id=4200 AND family='REQUEST' AND amount_kind='NONE';").await.unwrap();
    let damaged_key = counts.keys().next().unwrap();
    db.execute_batch(format!("DELETE FROM statistics_operations_quality WHERE row_key='{damaged_key}' AND metric='TOTAL_DURATION'")).await.unwrap();
    let damaged = OperationsEvidenceRepository::quality_with_budget(
        &db.runtime(),
        query.clone(),
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert!(
        damaged.rows.iter().any(|row| &row.row_key == damaged_key
            && row.definition_version.is_none()
            && row.bucket_id.is_none()),
        "a missing quality row stays visible to the completeness validator"
    );
    db.execute_batch(format!(
        "DELETE FROM statistics_operations_key WHERE row_key='{damaged_key}'"
    ))
    .await
    .unwrap();
    let absent_key = OperationsEvidenceRepository::quality_with_budget(
        &db.runtime(),
        query,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert!(absent_key.next.is_none());
    assert!(
        !absent_key
            .rows
            .iter()
            .any(|row| &row.row_key == damaged_key)
    );
    let remaining_samples = absent_key
        .rows
        .iter()
        .filter_map(|row| row.bucket_samples)
        .sum::<i64>();
    assert!(
        absent_key.coverage.scope_success_count > remaining_samples,
        "a completely absent projection key remains a count mismatch against real source successes"
    );
    assert_eq!(
        finance(db),
        before,
        "all evaluation and damaged-projection checks preserve source and financial facts"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_evaluation_quality_projection_and_receive_time_ties() {
    quality_projection_and_receive_cursor(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_evaluation_quality_projection_and_receive_time_ties() {
    quality_projection_and_receive_cursor(&database(true).await).await;
}

async fn source_budget_and_backend_completion(db: &TestDatabase) {
    start(db);
    let cancelled = OperationsReadBudget::default();
    cancelled.cancel();
    assert!(
        OperationsEvidenceRepository::terminals_with_budget(
            &db.runtime(),
            OperationsTerminalQuery {
                start_ms: 0,
                end_ms: 1,
                after: None,
                limit: 1,
            },
            cancelled
        )
        .await
        .is_err()
    );
    let budget = OperationsReadBudget::new(Duration::from_millis(25));
    let error = OperationsEvidenceRepository::read_budget_probe(&db.runtime(), budget)
        .await
        .unwrap_err();
    let cyder_database::error::PersistenceError::DatabaseFatal(Some(error)) = error else {
        panic!("expected an actual backend SQL error, got {error:?}");
    };
    let expected = match db.backend() {
        DatabaseBackendKind::Sqlite => "operations read budget expired",
        DatabaseBackendKind::Postgres => "statement timeout",
    };
    assert!(
        error.contains(expected),
        "the SQL backend must reject the read: {error}"
    );
    tokio::time::timeout(Duration::from_secs(1), async {
        while db.runtime().snapshot().active != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("read ownership ends only after backend completion and cleanup");
    let fresh = OperationsEvidenceRepository::terminals(
        &db.runtime(),
        OperationsTerminalQuery {
            start_ms: 0,
            end_ms: 1,
            after: None,
            limit: 1,
        },
    )
    .await
    .unwrap();
    assert!(
        fresh.facts.is_empty(),
        "an expired lease must not poison the next pool borrower"
    );
    let budget = OperationsReadBudget::default();
    let started = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let owned = db.runtime();
    let owned_budget = budget.clone();
    let owned_started = std::sync::Arc::clone(&started);
    let owned_release = std::sync::Arc::clone(&release);
    let caller = tokio::spawn(async move {
        OperationsEvidenceRepository::read_ownership_probe(
            &owned,
            owned_budget,
            owned_started,
            owned_release,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(1), started.notified())
        .await
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    budget.cancel();
    assert!(
        budget.has_active_reads(),
        "an abandoned caller still owns the open backend transaction"
    );
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        while budget.has_active_reads() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!budget.has_active_reads());
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_evaluation_sql_budget_and_backend_completion() {
    source_budget_and_backend_completion(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_evaluation_sql_budget_and_backend_completion() {
    source_budget_and_backend_completion(&database(true).await).await;
}

async fn event_notice_sequence_and_atomic_resend(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let event = event(10);
    let revision = settings.settings.revision;
    let first = OperationsRepository::apply_event_with_notification(
        &db.runtime(),
        event.clone(),
        None,
        revision,
        Some(NotificationPhase::First),
        None,
        0,
    )
    .await
    .unwrap();
    assert_eq!(first.sequence.unwrap().get(), 1);
    assert_eq!(first.admissions.len(), 1);
    assert_eq!(first.admissions[0].1, AdmissionDecision::Queued);
    let head = OperationsRepository::active_event(&db.runtime(), event.key())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head.stored.row_revision, 1);
    assert_eq!(head.next_notification_sequence.get(), 2);
    assert_eq!(head.last_notification_at_ms, Some(0));
    let duplicate = OperationsEvent::active(
        EventId::new(11).unwrap(),
        event.key(),
        event.evidence().clone(),
        false,
        0,
    )
    .unwrap();
    assert!(matches!(
        OperationsRepository::apply_event_with_notification(
            &db.runtime(),
            duplicate,
            None,
            revision,
            Some(NotificationPhase::First),
            None,
            0
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    assert!(matches!(
        OperationsRepository::apply_event_with_notification(
            &db.runtime(),
            event.clone(),
            Some(1),
            revision,
            Some(NotificationPhase::Repeat),
            None,
            1
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    let runtime = db.runtime();
    let left = OperationsRepository::apply_event_with_notification(
        &runtime,
        event.clone(),
        Some(1),
        revision,
        Some(NotificationPhase::Repeat),
        None,
        1_800_000,
    );
    let right = OperationsRepository::apply_event_with_notification(
        &runtime,
        event.clone(),
        Some(1),
        revision,
        Some(NotificationPhase::Repeat),
        None,
        1_800_000,
    );
    let (a, b) = tokio::join!(left, right);
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let repeated = a.or(b).unwrap();
    assert_eq!(repeated.sequence.unwrap().get(), 2);
    assert_eq!(repeated.stored.row_revision, 2);
    assert!(matches!(
        OperationsRepository::apply_event_with_notification(
            &db.runtime(),
            event.clone(),
            Some(2),
            SettingsRevision::new(1).unwrap(),
            Some(NotificationPhase::Repeat),
            None,
            3_600_000
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    let audit_for = |id, revision, now| {
        cyder_database::operation_audit::DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(id).unwrap(),
                OperationActor::from_verified_identity(
                    UserIdentity::try_new(2, "pre1_ops_manager").unwrap(),
                    UserRole::Manager,
                )
                .unwrap(),
                OperationKind::OperationsEventResend,
                OperationTarget::OperationsEvent { id: 10 },
                AuditSummary::Event {
                    silence_until: None,
                    reason: Some(OperationsReason::ReceiverRepair),
                },
                now,
                Some(revision),
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let resend = OperationsRepository::resend_event(
        &db.runtime(),
        event.id(),
        2,
        revision,
        audit_for(901, 3, 1_800_001),
        1_800_001,
    )
    .await
    .unwrap();
    assert_eq!(resend.sequence.unwrap().get(), 3);
    assert_eq!(resend.stored.row_revision, 3);
    let before = OperationsRepository::event_head(&db.runtime(), event.id())
        .await
        .unwrap();
    fail_trigger(db, "operation_audit", "INSERT").await;
    assert!(
        OperationsRepository::resend_event(
            &db.runtime(),
            event.id(),
            3,
            revision,
            audit_for(902, 4, 1_800_002),
            1_800_002
        )
        .await
        .is_err()
    );
    let after = OperationsRepository::event_head(&db.runtime(), event.id())
        .await
        .unwrap();
    assert_eq!(after.stored, before.stored);
    assert_eq!(
        after.next_notification_sequence,
        before.next_notification_sequence
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        3
    );
    drop_trigger(db, "operation_audit").await;
    let committed = OperationsRepository::resend_event(
        &db.runtime(),
        event.id(),
        3,
        revision,
        audit_for(902, 4, 1_800_002),
        1_800_002,
    )
    .await
    .unwrap();
    assert_eq!(committed.sequence.unwrap().get(), 4);
    assert!(matches!(
        OperationsRepository::resend_event(
            &db.runtime(),
            event.id(),
            3,
            revision,
            audit_for(902, 4, 1_800_002),
            1_800_002
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    let mut recovered = committed.stored.event;
    recovered
        .observe(
            RuleEvaluation {
                observation: ObservationState::Fresh,
                verdict: RuleVerdict::Healthy,
                trigger_hold_ms: 0,
                recovery_hold_ms: 0,
                permanent_gap: false,
            },
            Some(EventEvidence {
                affected_count: 0,
                window_start_ms: 0,
                window_end_ms: 1_800_003,
                sample_requests: vec![],
            }),
            1_800_003,
        )
        .unwrap();
    assert_eq!(recovered.lifecycle(), EventLifecycle::Recovered);
    let recovery = OperationsRepository::apply_event_with_notification(
        &db.runtime(),
        recovered,
        Some(4),
        revision,
        Some(NotificationPhase::Recovery),
        None,
        1_800_003,
    )
    .await
    .unwrap();
    assert_eq!(recovery.sequence.unwrap().get(), 1);
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        1
    );
    assert!(
        OperationsRepository::active_event(&db.runtime(), event.key())
            .await
            .unwrap()
            .is_none()
    );
    let historical = OperationsRepository::resend_event(
        &db.runtime(),
        event.id(),
        5,
        revision,
        audit_for(903, 6, 1_800_004),
        1_800_004,
    )
    .await
    .unwrap();
    assert_eq!(historical.sequence.unwrap().get(), 5);
    assert_eq!(
        historical.stored.event.lifecycle(),
        EventLifecycle::Recovered
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_event_notice_sequence_and_audited_resend_are_atomic() {
    event_notice_sequence_and_atomic_resend(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_event_notice_sequence_and_audited_resend_are_atomic() {
    event_notice_sequence_and_atomic_resend(&database(true).await).await;
}
fn event(id: i64) -> OperationsEvent {
    OperationsEvent::active(
        EventId::new(id).unwrap(),
        EventKey {
            rule: RuleKind::UpstreamAvailability,
            scope: EventScope::Service {
                provider_id: id,
                channel_api: ChannelApiId::ChatCompletions,
                operation: RequestOperation::Conversation,
                response_mode: ActualResponseMode::NonStreaming,
            },
        },
        EventEvidence {
            affected_count: 3,
            window_start_ms: 0,
            window_end_ms: 0,
            sample_requests: vec![],
        },
        false,
        0,
    )
    .unwrap()
}
fn envelope() -> cyder_database::StoredSecretEnvelope {
    cyder_database::StoredSecretEnvelope::new(vec![7; 32], vec![8; 24], 1, "a".repeat(64))
}
fn audit(
    id: i64,
    revision: i64,
    enabled: bool,
    secret_changed: bool,
) -> cyder_database::operation_audit::DatabaseMutationAudit {
    let actor = OperationActor::from_verified_identity(
        UserIdentity::try_new(1, "pre1_ops_admin").unwrap(),
        UserRole::Admin,
    )
    .unwrap();
    let root = AuditedOperation::new(
        OperationId::new(id).unwrap(),
        actor,
        OperationKind::NotificationSettingsUpdate,
        OperationTarget::NotificationSettings {},
        AuditSummary::NotificationSettings {
            webhook_enabled: enabled,
            email_enabled: false,
            secret_changed,
        },
        0,
        Some(revision),
        OperationLinks::default(),
    )
    .unwrap();
    cyder_database::operation_audit::DatabaseMutationAudit::new(root).unwrap()
}
async fn configure(db: &TestDatabase) -> StoredNotificationSettings {
    let mut current = OperationsRepository::settings(&db.runtime()).await.unwrap();
    current.settings.webhook = WebhookSettings {
        enabled: true,
        endpoint_configured: true,
        signing_key_configured: true,
    };
    current.secrets.webhook_url = Some(envelope());
    current.secrets.webhook_signing_key = Some(envelope());
    OperationsRepository::update_settings(
        &db.runtime(),
        current.settings.revision,
        current,
        audit(100, 2, true, true),
    )
    .await
    .unwrap()
}
fn notice(
    id: i64,
    event: &OperationsEvent,
    revision: SettingsRevision,
    phase: NotificationPhase,
) -> NotificationRequest {
    NotificationRequest {
        id: NotificationId::new(id).unwrap(),
        key: NotificationDedupKey {
            subject: NotificationSubject::Event {
                id: event.id(),
                version: event.version(),
            },
            phase,
            destination: NotificationDestination::Webhook {},
            settings_revision: revision,
            sequence: NotificationSequence::new(1).unwrap(),
        },
    }
}
async fn basic(db: &TestDatabase) {
    start(db);
    let settings = OperationsRepository::settings(&db.runtime()).await.unwrap();
    assert_eq!(settings.settings.revision.get(), 1);
    assert!(settings.settings.destinations().unwrap().is_empty());
    let settings = configure(db).await;
    let event = event(10);
    let request = notice(
        20,
        &event,
        settings.settings.revision,
        NotificationPhase::First,
    );
    let stored = OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![request.clone()],
        None,
        0,
    )
    .await
    .unwrap();
    assert_eq!(stored.row_revision, 1);
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), request, 0)
            .await
            .unwrap(),
        AdmissionDecision::AlreadyRecorded
    );
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.job.id().get(), 20);
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState {
            pending: 1,
            dispatching: 1
        }
    );
    OperationsRepository::finish(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        DeliveryOutcome::Accepted,
        1,
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(20).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Accepted
    );
    db.runtime().close_and_drain().await;
}
async fn database(postgres: bool) -> TestDatabase {
    if !postgres {
        return TestDatabase::new_sqlite_default("operations-notifications.sqlite").await;
    }
    const NAME: &str = "cyder_pre1_operations_notifications_test";
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated loopback PostgreSQL 17 URL required");
    let address = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
        .unwrap();
    let (authority, name) = address.split_once('/').unwrap();
    let (credential, host) = authority.rsplit_once('@').unwrap();
    assert!(credential == "postgres" || credential.starts_with("postgres:"));
    assert!(
        host.strip_prefix("127.0.0.1:")
            .and_then(|v| v.parse::<u16>().ok())
            .is_some_and(|v| v > 0)
    );
    assert_eq!(name, NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, NAME, "postgres");
    let db = TestDatabase::new_postgres(&url).await;
    assert_eq!(db.backend(), DatabaseBackendKind::Postgres);
    db
}
#[tokio::test]
async fn sqlite_atomic_event_outbox_dedup_claim_and_acceptance() {
    basic(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_atomic_event_outbox_dedup_claim_and_acceptance() {
    basic(&database(true).await).await;
}

async fn competition(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    for id in 10..18 {
        let event = event(id);
        OperationsRepository::apply_event(
            &db.runtime(),
            event.clone(),
            None,
            vec![notice(
                id + 100,
                &event,
                settings.settings.revision,
                NotificationPhase::First,
            )],
            None,
            0,
        )
        .await
        .unwrap();
    }
    let runtime = db.runtime();
    let calls = (30..38)
        .map(|id| OperationsRepository::claim(&runtime, AttemptId::new(id).unwrap(), 0))
        .collect::<Vec<_>>();
    let results = futures::future::join_all(calls).await;
    let claims = results
        .into_iter()
        .map(|r| r.unwrap())
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(claims.len(), 4);
    let ids = claims
        .iter()
        .map(|c| c.job.id())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(ids.len(), 4);
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState {
            pending: 8,
            dispatching: 4
        }
    );
    for claim in claims {
        OperationsRepository::finish(
            &db.runtime(),
            claim.job.id(),
            claim.attempt_id,
            DeliveryOutcome::Accepted,
            1,
            0,
            None,
        )
        .await
        .unwrap();
    }
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState {
            pending: 4,
            dispatching: 0
        }
    );
    db.runtime().close_and_drain().await;
}

async fn replacement(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    for id in 10..12 {
        let event = event(id);
        OperationsRepository::apply_event(
            &db.runtime(),
            event.clone(),
            None,
            vec![notice(
                id + 100,
                &event,
                settings.settings.revision,
                NotificationPhase::First,
            )],
            None,
            0,
        )
        .await
        .unwrap();
    }
    let inflight = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    let mut changed = settings.clone();
    changed.updated_at_ms = 1;
    OperationsRepository::update_settings(
        &db.runtime(),
        settings.settings.revision,
        changed,
        audit(101, 3, true, false),
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(111).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Superseded
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), inflight.job.id())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(31).unwrap(), 1)
            .await
            .unwrap()
            .is_none()
    );
    OperationsRepository::finish(
        &db.runtime(),
        inflight.job.id(),
        inflight.attempt_id,
        DeliveryOutcome::Accepted,
        2,
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    assert!(matches!(
        OperationsRepository::update_settings(
            &db.runtime(),
            settings.settings.revision,
            settings,
            audit(102, 3, true, false)
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    db.runtime().close_and_drain().await;
}

async fn fail_trigger(db: &TestDatabase, table: &str, operation: &str) {
    match db.backend() {
        DatabaseBackendKind::Sqlite=>db.execute_batch(format!("CREATE TRIGGER pre1_ops_reject BEFORE {operation} ON {table} BEGIN SELECT RAISE(ABORT,'injected operations failure'); END;")).await.unwrap(),
        DatabaseBackendKind::Postgres=>db.execute_batch(format!("CREATE FUNCTION pre1_ops_reject() RETURNS trigger LANGUAGE plpgsql AS $body$ BEGIN RAISE EXCEPTION 'injected operations failure'; END $body$; CREATE TRIGGER pre1_ops_reject BEFORE {operation} ON {table} FOR EACH ROW EXECUTE FUNCTION pre1_ops_reject();")).await.unwrap(),
    }
}
async fn drop_trigger(db: &TestDatabase, table: &str) {
    match db.backend() {
        DatabaseBackendKind::Sqlite => db
            .execute_batch("DROP TRIGGER pre1_ops_reject;")
            .await
            .unwrap(),
        DatabaseBackendKind::Postgres => db
            .execute_batch(format!(
                "DROP TRIGGER pre1_ops_reject ON {table}; DROP FUNCTION pre1_ops_reject();"
            ))
            .await
            .unwrap(),
    }
}

async fn rollback_and_unknown(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let event = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![notice(
            20,
            &event,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    fail_trigger(db, "operation_audit", "INSERT").await;
    let mut replacement = settings.clone();
    replacement.updated_at_ms = 1;
    assert!(
        OperationsRepository::update_settings(
            &db.runtime(),
            settings.settings.revision,
            replacement,
            audit(101, 3, true, false)
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        settings
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(20).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Pending
    );
    drop_trigger(db, "operation_audit").await;
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    fail_trigger(db, "operations_notification_attempt", "UPDATE").await;
    assert!(
        OperationsRepository::finish(
            &db.runtime(),
            claim.job.id(),
            claim.attempt_id,
            DeliveryOutcome::Accepted,
            1,
            0,
            None
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), claim.job.id())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .dispatching,
        1
    );
    drop_trigger(db, "operations_notification_attempt").await;
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(31).unwrap(), 15_000)
            .await
            .unwrap()
            .is_none()
    );
    let unknown = OperationsRepository::job(&db.runtime(), claim.job.id())
        .await
        .unwrap();
    assert_eq!(unknown.state(), DeliveryState::RetryPending);
    assert_eq!(unknown.last_outcome(), Some(DeliveryOutcome::Unknown));
    assert_eq!(unknown.attempt_count(), 1);
    assert_eq!(unknown.next_attempt_ms(), 75_000);
    let repeated = OperationsRepository::claim(&db.runtime(), AttemptId::new(32).unwrap(), 75_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(repeated.job.id(), claim.job.id());
    assert_eq!(repeated.job.attempt_count(), 2);
    assert!(matches!(
        OperationsRepository::finish(
            &db.runtime(),
            claim.job.id(),
            claim.attempt_id,
            DeliveryOutcome::Accepted,
            75_001,
            0,
            None
        )
        .await,
        Err(OperationsRepositoryError::StaleLease)
    ));
    OperationsRepository::finish(
        &db.runtime(),
        repeated.job.id(),
        repeated.attempt_id,
        DeliveryOutcome::Accepted,
        75_001,
        0,
        None,
    )
    .await
    .unwrap();
    db.runtime().close_and_drain().await;
}

async fn silence_and_recovery(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let mut event = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![notice(
            20,
            &event,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    event
        .silence(0, 86_400_000, OperationsReason::Investigation)
        .unwrap();
    OperationsRepository::apply_event(&db.runtime(), event.clone(), Some(1), vec![], None, 0)
        .await
        .unwrap();
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        1
    );
    let repeat = notice(
        21,
        &event,
        settings.settings.revision,
        NotificationPhase::Repeat,
    );
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), repeat, 1)
            .await
            .unwrap(),
        AdmissionDecision::Suppressed(SuppressionReason::Silenced)
    );
    let evaluation = RuleEvaluation {
        observation: ObservationState::Fresh,
        verdict: RuleVerdict::Healthy,
        trigger_hold_ms: 0,
        recovery_hold_ms: 0,
        permanent_gap: false,
    };
    event
        .observe(
            evaluation,
            Some(EventEvidence {
                affected_count: 0,
                window_start_ms: 0,
                window_end_ms: 2,
                sample_requests: vec![],
            }),
            2,
        )
        .unwrap();
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        Some(2),
        vec![notice(
            22,
            &event,
            settings.settings.revision,
            NotificationPhase::Recovery,
        )],
        None,
        2,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(20).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Cancelled
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(31).unwrap(), 86_400_001)
            .await
            .unwrap()
            .is_none(),
        "no obsolete failure/recovery pair after silence expires"
    );
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 2, 500)
            .await
            .unwrap()
            .terminal_events,
        1
    );
    assert!(matches!(
        OperationsRepository::event(&db.runtime(), event.id()).await,
        Err(OperationsRepositoryError::NotFound)
    ));
    db.runtime().close_and_drain().await;
}

macro_rules! paired {
    ($sqlite:ident,$pg:ident,$run:ident)=>{
        #[tokio::test] async fn $sqlite() {$run(&database(false).await).await;}
        #[tokio::test] #[ignore="explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"] async fn $pg() {$run(&database(true).await).await;}
    }
}
paired!(
    sqlite_four_senders_and_competing_claims,
    postgres17_four_senders_and_competing_claims,
    competition
);
paired!(
    sqlite_configuration_cas_and_inflight_boundary,
    postgres17_configuration_cas_and_inflight_boundary,
    replacement
);
paired!(
    sqlite_audit_rollback_and_unknown_lease,
    postgres17_audit_rollback_and_unknown_lease,
    rollback_and_unknown
);
paired!(
    sqlite_silence_recovery_and_retention,
    postgres17_silence_recovery_and_retention,
    silence_and_recovery
);

async fn queue_bound(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let event = event(10);
    OperationsRepository::apply_event(&db.runtime(), event.clone(), None, vec![], None, 0)
        .await
        .unwrap();
    let request = notice(
        20,
        &event,
        settings.settings.revision,
        NotificationPhase::Repeat,
    );
    let payload =
        serde_json::to_string(&DeliveryJob::new(request.id, request.key, 0).unwrap()).unwrap();
    assert!(
        !payload.contains('\''),
        "fixed, closed fixture payload only"
    );
    let numbers = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<10000)"
        }
        DatabaseBackendKind::Postgres => "WITH seq(n) AS (SELECT generate_series(1,10000))",
    };
    db.execute_batch(format!("{numbers} INSERT INTO operations_notification_admission(id,event_id,event_version,phase,notice_sequence,settings_revision,destination_key,decision,occurred_at) SELECT 1000+n,10,1,'REPEAT',n,2,'{{\"type\":\"WEBHOOK\"}}','QUEUED',0 FROM seq;")).await.unwrap();
    db.execute_batch(format!("{numbers} INSERT INTO operations_notification_outbox(id,event_id,settings_revision,state,created_at,expires_at,next_attempt_at,job_payload) SELECT 1000+n,10,2,'PENDING',0,86400000,0,replace(replace('{payload}','\"id\":20','\"id\":'||CAST(1000+n AS TEXT)),'\"sequence\":1','\"sequence\":'||CAST(n AS TEXT)) FROM seq; UPDATE operations_notification_gate SET pending_count=10000 WHERE id=1;")).await.unwrap();
    let rejected = notice(
        20000,
        &event,
        settings.settings.revision,
        NotificationPhase::First,
    );
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), rejected.clone(), 0)
            .await
            .unwrap(),
        AdmissionDecision::Suppressed(SuppressionReason::Backpressure)
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        10000
    );
    assert_eq!(
        rows(
            db,
            "SELECT decision AS value FROM operations_notification_admission WHERE id=20000"
        ),
        vec!["BACKPRESSURE"]
    );
    assert_eq!(
        rows(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operations_notification_outbox WHERE id=20000"
        ),
        vec!["0"]
    );
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30000).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    OperationsRepository::finish(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        DeliveryOutcome::Accepted,
        1,
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        9999
    );
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), rejected, 1)
            .await
            .unwrap(),
        AdmissionDecision::AlreadyRecorded
    );
    let mut repeat = notice(
        20001,
        &event,
        settings.settings.revision,
        NotificationPhase::Repeat,
    );
    repeat.key.sequence = NotificationSequence::new(10001).unwrap();
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), repeat, 1)
            .await
            .unwrap(),
        AdmissionDecision::Queued
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        10000
    );
    db.runtime().close_and_drain().await;
}

async fn upgrade(db: &TestDatabase) {
    previous::install_21(db).await;
    db.upgrade_to_notifications_boundary_for_test().unwrap();
    assert!(!finance(db)["requests"].as_array().unwrap().is_empty());
    assert!(!finance(db)["ledger"].as_array().unwrap().is_empty());
    // Reconstruct the exact prior prefix in this disposable fixture only.
    db.execute_batch("DROP TABLE operations_notification_attempt; DROP TABLE operations_notification_outbox; DROP TABLE operations_notification_admission; DROP TABLE operations_event_stage; DROP TABLE operations_event; DROP TABLE operations_notification_gate; DROP TABLE operations_notification_settings; DELETE FROM __diesel_schema_migrations WHERE version='20261004090000';").await.unwrap();
    assert_eq!(previous::baseline::markers(db).len(), 24);
    let actor = OperationActor::from_verified_identity(
        UserIdentity::try_new(1, "pre1_ops_admin").unwrap(),
        UserRole::Admin,
    )
    .unwrap();
    let root = AuditedOperation::new(
        OperationId::new(500000).unwrap(),
        actor,
        OperationKind::StatisticsReconcile,
        OperationTarget::Statistics {},
        AuditSummary::Execution {},
        0,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let stage = OperationStage::first(
        &root,
        OperationPhase::Started,
        OperationResult::Accepted,
        0,
        None,
    )
    .unwrap();
    cyder_database::operation_audit::OperationAuditRepository::record_stage(
        &db.runtime(),
        root,
        stage,
    )
    .await
    .unwrap();
    let before = finance(db);
    let audit = rows(
        db,
        "SELECT root_payload AS value FROM operation_audit ORDER BY id",
    );
    let stages = rows(
        db,
        "SELECT stage_payload AS value FROM operation_audit_stage ORDER BY operation_id,sequence",
    );
    db.upgrade_to_notifications_boundary_for_test().unwrap();
    assert_eq!(previous::baseline::markers(db).len(), 25);
    assert_eq!(finance(db), before);
    assert_eq!(
        rows(
            db,
            "SELECT root_payload AS value FROM operation_audit ORDER BY id"
        ),
        audit
    );
    assert_eq!(
        rows(
            db,
            "SELECT stage_payload AS value FROM operation_audit_stage ORDER BY operation_id,sequence"
        ),
        stages
    );
    let settings = configure(db).await;
    let event = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![notice(
            20,
            &event,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    db.upgrade_to_notifications_boundary_for_test().unwrap();
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        settings
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(20).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Pending
    );
    assert_eq!(finance(db), before);
    assert_eq!(previous::baseline::markers(db).len(), 25);
    db.runtime().close_and_drain().await;
}

async fn retention_protection(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let mut event = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        None,
        vec![notice(
            20,
            &event,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS, 500)
            .await
            .unwrap()
            .terminal_events,
        0
    );
    event
        .observe(
            RuleEvaluation {
                observation: ObservationState::Fresh,
                verdict: RuleVerdict::Healthy,
                trigger_hold_ms: 0,
                recovery_hold_ms: 0,
                permanent_gap: false,
            },
            Some(EventEvidence {
                affected_count: 0,
                window_start_ms: 0,
                window_end_ms: 1,
                sample_requests: vec![],
            }),
            1,
        )
        .unwrap();
    OperationsRepository::apply_event(&db.runtime(), event.clone(), Some(1), vec![], None, 1)
        .await
        .unwrap();
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
            .await
            .unwrap()
            .terminal_events,
        0,
        "unfinished child protects recovered parent"
    );
    assert_eq!(
        OperationsRepository::event(&db.runtime(), event.id())
            .await
            .unwrap()
            .event
            .lifecycle(),
        EventLifecycle::Recovered
    );
    OperationsRepository::finish(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        DeliveryOutcome::Unknown,
        EVENT_RETENTION_MS + 1,
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
            .await
            .unwrap()
            .terminal_events,
        0,
        "attempts retain 30 days after terminal job"
    );
    let removed = OperationsRepository::cleanup(
        &db.runtime(),
        EVENT_RETENTION_MS + ATTEMPT_RETENTION_MS + 1,
        500,
    )
    .await
    .unwrap();
    assert_eq!(removed.attempt_details, 1);
    assert_eq!(removed.terminal_jobs, 1);
    assert_eq!(removed.terminal_events, 1);
    assert!(
        OperationsRepository::cleanup(
            &db.runtime(),
            EVENT_RETENTION_MS + ATTEMPT_RETENTION_MS + 1,
            501
        )
        .await
        .is_err()
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_queue_ten_thousand_bound,
    postgres17_queue_ten_thousand_bound,
    queue_bound
);
paired!(
    sqlite_prefix_upgrade_and_source_financial_preservation,
    postgres17_prefix_upgrade_and_source_financial_preservation,
    upgrade
);
paired!(
    sqlite_active_and_unfinished_retention_protection,
    postgres17_active_and_unfinished_retention_protection,
    retention_protection
);

async fn retention_batch_bound(db: &TestDatabase) {
    previous::install_21(db).await;
    start(db);
    configure(db).await;
    let before_finance = finance(db);
    assert!(!before_finance["requests"].as_array().unwrap().is_empty());
    assert!(!before_finance["ledger"].as_array().unwrap().is_empty());
    let audit_before = rows(
        db,
        "SELECT CAST(id AS TEXT)||':'||operation_kind AS value FROM operation_audit ORDER BY id",
    );
    let mut terminal = event(10);
    OperationsRepository::apply_event(&db.runtime(), terminal.clone(), None, vec![], None, 0)
        .await
        .unwrap();
    terminal.close_by_configuration(1).unwrap();
    OperationsRepository::apply_event(&db.runtime(), terminal.clone(), Some(1), vec![], None, 1)
        .await
        .unwrap();
    // 260 parents, two stages and one suppressed admission each: 1040 actual rows.
    let payload = serde_json::to_string(&terminal).unwrap();
    let mut seed = String::new();
    for offset in 1..260 {
        let id = 10 + offset;
        let row = payload.replace("\"id\":10", &format!("\"id\":{id}"));
        seed.push_str(&format!("INSERT INTO operations_event(id,event_key,version,row_revision,lifecycle,observation,occurred_at,last_seen,terminal_at,event_payload) VALUES({id},'retention-{id}',2,2,'CLOSED_BY_CONFIGURATION','FRESH',0,0,1,'{row}'); INSERT INTO operations_event_stage VALUES({id},1,'ACTIVE',0),({id},2,'CLOSED_BY_CONFIGURATION',1);"));
    }
    for id in 10..270 {
        seed.push_str(&format!("INSERT INTO operations_notification_admission VALUES({}, {id},1,'FIRST',1,1,'{{\"type\":\"WEBHOOK\"}}','UNCONFIGURED',0);",1000+id));
    }
    db.execute_batch(seed).await.unwrap();
    let first = OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
        .await
        .unwrap();
    assert_eq!(first.deleted_rows, 500);
    assert!(first.last_cursor.is_some());
    assert_eq!(first.attempt_details, 0);
    let second = OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
        .await
        .unwrap();
    assert_eq!(second.deleted_rows, 500);
    let third = OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
        .await
        .unwrap();
    assert_eq!(third.deleted_rows, 40);
    assert_eq!(
        first.terminal_events + second.terminal_events + third.terminal_events,
        260
    );
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
            .await
            .unwrap()
            .deleted_rows,
        0
    );
    assert_eq!(finance(db), before_finance);
    assert_eq!(
        rows(
            db,
            "SELECT CAST(id AS TEXT)||':'||operation_kind AS value FROM operation_audit ORDER BY id"
        ),
        audit_before,
        "operation audit is retained even after the 90-day event deadline"
    );
    let stopped = OperationsReadBudget::new(Duration::ZERO);
    assert!(
        OperationsRepository::cleanup_with_budget(
            &db.runtime(),
            EVENT_RETENTION_MS + 1,
            500,
            stopped
        )
        .await
        .is_err()
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_retention_physical_batch_bound_and_progress,
    postgres17_retention_physical_batch_bound_and_progress,
    retention_batch_bound
);

async fn suppressed_test_retention(db: &TestDatabase) {
    start(db);
    let settings = OperationsRepository::settings(&db.runtime()).await.unwrap();
    let revision = settings.settings.revision;
    let request = |id| NotificationRequest {
        id: NotificationId::new(id).unwrap(),
        key: NotificationDedupKey {
            subject: NotificationSubject::Test {},
            phase: NotificationPhase::Test,
            destination: NotificationDestination::Webhook {},
            settings_revision: revision,
            sequence: NotificationSequence::new(id).unwrap(),
        },
    };
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), request(1000), 0)
            .await
            .unwrap(),
        AdmissionDecision::Suppressed(SuppressionReason::Unconfigured)
    );
    OperationsRepository::apply_event(
        &db.runtime(),
        event(10),
        None,
        vec![notice(20, &event(10), revision, NotificationPhase::First)],
        None,
        0,
    )
    .await
    .unwrap();
    let mut seed = String::new();
    for id in 1001..1501 {
        seed.push_str(&format!("INSERT INTO operations_notification_admission VALUES({id},NULL,NULL,'TEST',{id},1,'{{\"type\":\"WEBHOOK\"}}','UNCONFIGURED',0);"));
    }
    db.execute_batch(seed).await.unwrap();
    OperationsRepository::admit(&db.runtime(), request(2000), 1)
        .await
        .unwrap();
    let configured = configure(db).await;
    let mut queued = request(3000);
    queued.key.settings_revision = configured.settings.revision;
    assert_eq!(
        OperationsRepository::admit(&db.runtime(), queued, 0)
            .await
            .unwrap(),
        AdmissionDecision::Queued
    );
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS - 1, 500)
            .await
            .unwrap()
            .deleted_rows,
        0
    );
    let first = OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS, 500)
        .await
        .unwrap();
    assert_eq!(first.deleted_rows, 500);
    assert_eq!(first.terminal_jobs, 0);
    assert_eq!(first.terminal_events, 0);
    assert_eq!(first.last_cursor.unwrap().id, 1499);
    let remaining = OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS, 1)
        .await
        .unwrap();
    assert_eq!(remaining.deleted_rows, 1);
    assert_eq!(remaining.last_cursor.unwrap().id, 1500);
    assert_eq!(
        rows(
            db,
            "SELECT CAST(id AS TEXT) AS value FROM operations_notification_admission ORDER BY id"
        ),
        ["20", "2000", "3000"],
        "active event admissions, newer tests and unfinished jobs retain their records"
    );
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS, 500)
            .await
            .unwrap()
            .deleted_rows,
        0
    );
    assert_eq!(
        OperationsRepository::cleanup(&db.runtime(), EVENT_RETENTION_MS + 1, 500)
            .await
            .unwrap()
            .deleted_rows,
        1
    );
    assert_eq!(
        rows(
            db,
            "SELECT CAST(id AS TEXT) AS value FROM operations_notification_admission ORDER BY id"
        ),
        ["20", "3000"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_suppressed_test_retention_cutoff_batch_bound_and_progress,
    postgres17_suppressed_test_retention_cutoff_batch_bound_and_progress,
    suppressed_test_retention
);

async fn retention_finish_race(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let mut terminal = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        terminal.clone(),
        None,
        vec![notice(
            20,
            &terminal,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    terminal.close_by_configuration(1).unwrap();
    OperationsRepository::apply_event(&db.runtime(), terminal, Some(1), vec![], None, 1)
        .await
        .unwrap();
    let now = EVENT_RETENTION_MS + 1;
    let runtime = db.runtime();
    let (finished, cleaned) = tokio::join!(
        OperationsRepository::finish(
            &runtime,
            claim.job.id(),
            claim.attempt_id,
            DeliveryOutcome::Unknown,
            now,
            0,
            None
        ),
        OperationsRepository::cleanup(&runtime, now, 500)
    );
    finished.unwrap();
    assert_eq!(cleaned.unwrap().deleted_rows, 0);
    assert!(
        OperationsRepository::event(&runtime, EventId::new(10).unwrap())
            .await
            .is_ok()
    );
    assert_eq!(
        OperationsRepository::attempts(&runtime, claim.job.id())
            .await
            .unwrap()
            .len(),
        1
    );
    // Competing claim and cleanup at the same instant cannot delete an active
    // parent or a newly terminal job. The notification gate linearizes both.
    let (claimed, cleaned) = tokio::join!(
        OperationsRepository::claim(&runtime, AttemptId::new(31).unwrap(), now),
        OperationsRepository::cleanup(&runtime, now, 500)
    );
    assert!(claimed.unwrap().is_none());
    assert_eq!(cleaned.unwrap().deleted_rows, 0);
    runtime.close_and_drain().await;
}
paired!(
    sqlite_retention_same_instant_finish_claim_and_cleanup,
    postgres17_retention_same_instant_finish_claim_and_cleanup,
    retention_finish_race
);

async fn event_audit_atomicity(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let mut event = event(10);
    OperationsRepository::apply_event(&db.runtime(), event.clone(), None, vec![], None, 0)
        .await
        .unwrap();
    event
        .silence(0, 100_000, OperationsReason::Investigation)
        .unwrap();
    let actor = OperationActor::from_verified_identity(
        UserIdentity::try_new(2, "pre1_ops_manager").unwrap(),
        UserRole::Manager,
    )
    .unwrap();
    let root = AuditedOperation::new(
        OperationId::new(200).unwrap(),
        actor,
        OperationKind::OperationsEventSilence,
        OperationTarget::OperationsEvent { id: 10 },
        AuditSummary::Event {
            silence_until: Some(100_000),
            reason: Some(OperationsReason::Investigation),
        },
        0,
        Some(2),
        OperationLinks::default(),
    )
    .unwrap();
    let audit = cyder_database::operation_audit::DatabaseMutationAudit::new(root).unwrap();
    fail_trigger(db, "operation_audit", "INSERT").await;
    assert!(
        OperationsRepository::apply_event(
            &db.runtime(),
            event.clone(),
            Some(1),
            vec![],
            Some(audit.clone()),
            0
        )
        .await
        .is_err()
    );
    assert!(
        !OperationsRepository::event(&db.runtime(), event.id())
            .await
            .unwrap()
            .event
            .is_silenced(0)
    );
    drop_trigger(db, "operation_audit").await;
    OperationsRepository::apply_event(
        &db.runtime(),
        event.clone(),
        Some(1),
        vec![],
        Some(audit),
        0,
    )
    .await
    .unwrap();
    assert!(
        OperationsRepository::event(&db.runtime(), event.id())
            .await
            .unwrap()
            .event
            .is_silenced(0)
    );
    assert_eq!(
        rows(
            db,
            "SELECT permission AS value FROM operation_audit WHERE id=200"
        ),
        vec!["OPERATIONS_EVENT_MANAGE"]
    );
    let fresh = crate::event(11);
    let invalid = notice(
        300,
        &event,
        settings.settings.revision,
        NotificationPhase::First,
    );
    assert!(
        OperationsRepository::apply_event(
            &db.runtime(),
            fresh.clone(),
            None,
            vec![invalid],
            None,
            0
        )
        .await
        .is_err()
    );
    assert!(matches!(
        OperationsRepository::event(&db.runtime(), fresh.id()).await,
        Err(OperationsRepositoryError::NotFound)
    ));
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_event_and_audit_atomicity,
    postgres17_event_and_audit_atomicity,
    event_audit_atomicity
);

async fn settings_cas_race(db: &TestDatabase) {
    start(db);
    let current = configure(db).await;
    let mut first = current.clone();
    first.updated_at_ms = 1;
    let mut second = current.clone();
    second.updated_at_ms = 2;
    let runtime = db.runtime();
    let (a, b) = tokio::join!(
        OperationsRepository::update_settings(
            &runtime,
            current.settings.revision,
            first,
            audit(101, 3, true, false)
        ),
        OperationsRepository::update_settings(
            &runtime,
            current.settings.revision,
            second,
            audit(102, 3, true, false)
        )
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert!(
        matches!(a, Err(OperationsRepositoryError::Conflict))
            || matches!(b, Err(OperationsRepositoryError::Conflict))
    );
    assert_eq!(
        OperationsRepository::settings(&runtime)
            .await
            .unwrap()
            .settings
            .revision
            .get(),
        3
    );
    assert_eq!(
        rows(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit WHERE id IN(101,102)"
        ),
        vec!["1"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_concurrent_settings_cas,
    postgres17_concurrent_settings_cas,
    settings_cas_race
);

async fn destination_isolation(db: &TestDatabase) {
    start(db);
    let mut settings = configure(db).await;
    settings.settings.smtp = Some(SmtpSettings {
        enabled: true,
        host: "relay.example.invalid".into(),
        port: 465,
        security: SmtpSecurity::Smtps,
        username_configured: true,
        password_configured: true,
        sender: OperationsMailbox::parse("ops@example.invalid").unwrap(),
        recipients: vec![
            OperationsMailbox::parse("a@example.invalid").unwrap(),
            OperationsMailbox::parse("b@example.invalid").unwrap(),
        ],
    });
    settings.secrets.smtp_username = Some(envelope());
    settings.secrets.smtp_password = Some(envelope());
    let actor = OperationActor::from_verified_identity(
        UserIdentity::try_new(1, "pre1_ops_admin").unwrap(),
        UserRole::Admin,
    )
    .unwrap();
    let root = AuditedOperation::new(
        OperationId::new(101).unwrap(),
        actor,
        OperationKind::NotificationSettingsUpdate,
        OperationTarget::NotificationSettings {},
        AuditSummary::NotificationSettings {
            webhook_enabled: true,
            email_enabled: true,
            secret_changed: true,
        },
        0,
        Some(3),
        OperationLinks::default(),
    )
    .unwrap();
    let expected = settings.settings.revision;
    let settings = OperationsRepository::update_settings(
        &db.runtime(),
        expected,
        settings,
        cyder_database::operation_audit::DatabaseMutationAudit::new(root).unwrap(),
    )
    .await
    .unwrap();
    let event = event(10);
    let requests = settings
        .settings
        .destinations()
        .unwrap()
        .into_iter()
        .enumerate()
        .map(|(index, destination)| {
            let mut request = notice(
                20 + index as i64,
                &event,
                settings.settings.revision,
                NotificationPhase::First,
            );
            request.key.destination = destination;
            request
        })
        .collect();
    OperationsRepository::apply_event(&db.runtime(), event, None, requests, None, 0)
        .await
        .unwrap();
    for attempt in 40..43 {
        let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(attempt).unwrap(), 0)
            .await
            .unwrap()
            .unwrap();
        let outcome = if claim.job.id().get() == 21 {
            DeliveryOutcome::PermanentFailure
        } else {
            DeliveryOutcome::Accepted
        };
        OperationsRepository::finish(
            &db.runtime(),
            claim.job.id(),
            claim.attempt_id,
            outcome,
            1,
            0,
            None,
        )
        .await
        .unwrap();
    }
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    for (id, state) in [
        (20, DeliveryState::Accepted),
        (21, DeliveryState::Failed),
        (22, DeliveryState::Accepted),
    ] {
        assert_eq!(
            OperationsRepository::job(&db.runtime(), NotificationId::new(id).unwrap())
                .await
                .unwrap()
                .state(),
            state
        );
    }
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_webhook_and_each_mailbox_results_are_independent,
    postgres17_webhook_and_each_mailbox_results_are_independent,
    destination_isolation
);

async fn event_budget_and_locked_transaction(db: &TestDatabase) {
    use diesel::{Connection, connection::SimpleConnection};
    start(db);
    let settings = configure(db).await;
    let candidate = event(10);
    let expired = OperationsReadBudget::new(Duration::ZERO);
    assert!(
        OperationsRepository::apply_event_with_notification_budget(
            &db.runtime(),
            candidate.clone(),
            None,
            settings.settings.revision,
            Some(NotificationPhase::First),
            0,
            expired.clone()
        )
        .await
        .is_err()
    );
    assert!(!expired.has_active_reads());
    assert!(
        OperationsRepository::active_event(&db.runtime(), candidate.key())
            .await
            .unwrap()
            .is_none()
    );
    enum Lock {
        Sqlite(diesel::SqliteConnection),
        Postgres(diesel::PgConnection),
    }
    let mut lock = match db.runtime().backend() {
        DatabaseBackendKind::Sqlite => {
            let mut connection = diesel::SqliteConnection::establish(db.database_url()).unwrap();
            connection.batch_execute("BEGIN IMMEDIATE;").unwrap();
            Lock::Sqlite(connection)
        }
        DatabaseBackendKind::Postgres => {
            let mut connection = diesel::PgConnection::establish(db.database_url()).unwrap();
            connection
                .batch_execute("BEGIN; UPDATE operations_notification_gate SET id=id WHERE id=1;")
                .unwrap();
            Lock::Postgres(connection)
        }
    };
    let budget = OperationsReadBudget::new(Duration::from_millis(40));
    let began = std::time::Instant::now();
    assert!(
        OperationsRepository::apply_event_with_notification_budget(
            &db.runtime(),
            candidate.clone(),
            None,
            settings.settings.revision,
            Some(NotificationPhase::First),
            0,
            budget.clone()
        )
        .await
        .is_err()
    );
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "write must share the short remaining tick budget"
    );
    match &mut lock {
        Lock::Sqlite(c) => c.batch_execute("ROLLBACK;").unwrap(),
        Lock::Postgres(c) => c.batch_execute("ROLLBACK;").unwrap(),
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    while budget.has_active_reads() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(
        !budget.has_active_reads(),
        "ownership ends after actual rollback and connection cleanup"
    );
    assert!(
        OperationsRepository::active_event(&db.runtime(), candidate.key())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime())
            .await
            .unwrap()
            .pending,
        0
    );
    let saved = OperationsRepository::apply_event_with_notification_budget(
        &db.runtime(),
        candidate.clone(),
        None,
        settings.settings.revision,
        Some(NotificationPhase::First),
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert_eq!(saved.stored.row_revision, 1);
    assert_eq!(saved.sequence.unwrap().get(), 1);
    let page = OperationsRepository::active_page_with_budget(
        &db.runtime(),
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].stored, saved.stored);
    assert!(
        OperationsRepository::active_page_with_budget(
            &db.runtime(),
            candidate.id().get(),
            OperationsReadBudget::default()
        )
        .await
        .unwrap()
        .is_empty()
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_event_write_budget_rolls_back_locked_work_and_reuses_connection() {
    event_budget_and_locked_transaction(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_event_write_budget_rolls_back_locked_work_and_reuses_connection() {
    event_budget_and_locked_transaction(&database(true).await).await;
}

async fn claim_event_snapshot_and_safe_result(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let active = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        active.clone(),
        None,
        vec![notice(
            20,
            &active,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    let claim = OperationsRepository::claim_with_budget(
        &db.runtime(),
        AttemptId::new(30).unwrap(),
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(claim.event.as_ref(), Some(&active));
    let mut recovered = active.clone();
    recovered
        .observe(
            RuleEvaluation {
                verdict: RuleVerdict::Healthy,
                observation: ObservationState::Fresh,
                trigger_hold_ms: 0,
                recovery_hold_ms: 0,
                permanent_gap: false,
            },
            Some(active.evidence().clone()),
            1,
        )
        .unwrap();
    assert_eq!(recovered.lifecycle(), EventLifecycle::Recovered);
    OperationsRepository::apply_event(&db.runtime(), recovered, Some(1), vec![], None, 1)
        .await
        .unwrap();
    assert_eq!(
        claim.event.as_ref().unwrap().lifecycle(),
        EventLifecycle::Active
    );
    assert_eq!(claim.event.as_ref().unwrap().version().get(), 1);
    let bad = DeliveryResult {
        outcome: DeliveryOutcome::Accepted,
        code: DeliveryCode::Accepted,
        http_status: None,
        smtp_status: Some(250),
        retry_after_ms: None,
    };
    assert!(
        OperationsRepository::finish_result_with_budget(
            &db.runtime(),
            claim.job.id(),
            claim.attempt_id,
            bad,
            1,
            0,
            OperationsReadBudget::default()
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), claim.job.id())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    assert_eq!(
        OperationsRepository::attempts(&db.runtime(), claim.job.id())
            .await
            .unwrap()[0]
            .result,
        None
    );
    let result = DeliveryResult {
        outcome: DeliveryOutcome::Accepted,
        code: DeliveryCode::Accepted,
        http_status: Some(204),
        smtp_status: None,
        retry_after_ms: None,
    };
    OperationsRepository::finish_result_with_budget(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        result,
        1,
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap();
    let attempts = OperationsRepository::attempts(&db.runtime(), claim.job.id())
        .await
        .unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].result, Some(result));
    assert_eq!(attempts[0].finished_at_ms, Some(1));
    assert!(matches!(
        OperationsRepository::finish_result_with_budget(
            &db.runtime(),
            claim.job.id(),
            AttemptId::new(31).unwrap(),
            result,
            1,
            0,
            OperationsReadBudget::default()
        )
        .await,
        Err(OperationsRepositoryError::StaleLease)
    ));
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_claim_freezes_event_and_result_is_atomic,
    postgres17_claim_freezes_event_and_result_is_atomic,
    claim_event_snapshot_and_safe_result
);

async fn silenced_scan_fairness(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let mut active = event(10);
    OperationsRepository::apply_event(&db.runtime(), active.clone(), None, vec![], None, 0)
        .await
        .unwrap();
    for id in 200..700 {
        let mut request = notice(
            id,
            &active,
            settings.settings.revision,
            NotificationPhase::Repeat,
        );
        request.key.sequence = NotificationSequence::new(id).unwrap();
        assert_eq!(
            OperationsRepository::admit(&db.runtime(), request, 0)
                .await
                .unwrap(),
            AdmissionDecision::Queued
        );
    }
    active
        .silence(0, 100_000, OperationsReason::PlannedMaintenance)
        .unwrap();
    OperationsRepository::apply_event(&db.runtime(), active, Some(1), vec![], None, 0)
        .await
        .unwrap();
    let id = NotificationId::new(1000).unwrap();
    OperationsRepository::admit(
        &db.runtime(),
        NotificationRequest {
            id,
            key: NotificationDedupKey {
                subject: NotificationSubject::Test {},
                phase: NotificationPhase::Test,
                destination: NotificationDestination::Webhook {},
                settings_revision: settings.settings.revision,
                sequence: NotificationSequence::new(1).unwrap(),
            },
        },
        0,
    )
    .await
    .unwrap();
    assert!(
        OperationsRepository::claim_with_budget(
            &db.runtime(),
            AttemptId::new(2000).unwrap(),
            0,
            OperationsReadBudget::default()
        )
        .await
        .unwrap()
        .is_none()
    );
    let claim = OperationsRepository::claim_with_budget(
        &db.runtime(),
        AttemptId::new(2001).unwrap(),
        0,
        OperationsReadBudget::default(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(claim.job.id(), id);
    assert!(claim.event.is_none());
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState {
            pending: 501,
            dispatching: 1
        }
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_silenced_head_page_does_not_starve_later_destination,
    postgres17_silenced_head_page_does_not_starve_later_destination,
    silenced_scan_fairness
);

fn test_command_audit(id: i64, revision: i64) -> AuditedOperation {
    AuditedOperation::new(
        OperationId::new(id).unwrap(),
        OperationActor::from_verified_identity(
            UserIdentity::try_new(1, "pre1_ops_admin").unwrap(),
            UserRole::Admin,
        )
        .unwrap(),
        OperationKind::NotificationTest,
        OperationTarget::NotificationSettings {},
        AuditSummary::Execution {},
        0,
        Some(revision),
        OperationLinks::default(),
    )
    .unwrap()
}
async fn management_test_atomic_snapshot(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    let revision = settings.settings.revision;
    let baseline = rows(
        db,
        "SELECT root_payload AS value FROM operation_audit ORDER BY id",
    );
    let queue = OperationsRepository::queue(&db.runtime()).await.unwrap();
    fail_trigger(db, "operation_audit_stage", "INSERT").await;
    assert!(
        OperationsRepository::admit_notification_test(
            &db.runtime(),
            revision,
            NotificationSequence::new(71).unwrap(),
            test_command_audit(170, revision.get()),
            10
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        queue
    );
    assert!(
        rows(
            db,
            "SELECT CAST(id AS TEXT) AS value FROM operations_notification_admission"
        )
        .is_empty()
    );
    assert_eq!(
        rows(
            db,
            "SELECT root_payload AS value FROM operation_audit ORDER BY id"
        ),
        baseline
    );
    drop_trigger(db, "operation_audit_stage").await;
    let first = OperationsRepository::admit_notification_test(
        &db.runtime(),
        revision,
        NotificationSequence::new(71).unwrap(),
        test_command_audit(171, revision.get()),
        10,
    )
    .await
    .unwrap();
    assert!(!first.replayed);
    assert_eq!(first.admissions.len(), 1);
    assert_eq!(first.admissions[0].1, AdmissionDecision::Queued);
    let roots = rows(
        db,
        "SELECT root_payload AS value FROM operation_audit ORDER BY id",
    );
    let repeated = OperationsRepository::admit_notification_test(
        &db.runtime(),
        revision,
        NotificationSequence::new(71).unwrap(),
        test_command_audit(172, revision.get()),
        11,
    )
    .await
    .unwrap();
    assert!(repeated.replayed);
    assert_eq!(first.admissions, repeated.admissions);
    assert_eq!(
        rows(
            db,
            "SELECT root_payload AS value FROM operation_audit ORDER BY id"
        ),
        roots
    );
    let stages = rows(
        db,
        "SELECT phase AS value FROM operation_audit_stage WHERE operation_id=171 ORDER BY sequence",
    );
    assert_eq!(stages, ["STARTED", "SUCCEEDED"]);
    let record = OperationsRepository::delivery_detail(&db.runtime(), first.admissions[0].0)
        .await
        .unwrap();
    assert_eq!(record.job.unwrap().state(), DeliveryState::Pending);
    assert!(record.attempts.is_empty());
    assert_eq!(
        OperationsRepository::deliveries_page(&db.runtime(), OperationsDeliveryQuery::default())
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        OperationsRepository::deliveries_page(
            &db.runtime(),
            OperationsDeliveryQuery {
                limit: 101,
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    assert!(matches!(
        OperationsRepository::admit_notification_test(
            &db.runtime(),
            SettingsRevision::new(1).unwrap(),
            NotificationSequence::new(72).unwrap(),
            test_command_audit(173, 1),
            12
        )
        .await,
        Err(OperationsRepositoryError::Conflict)
    ));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_management_test_audit_rollback_and_idempotent_read_snapshot() {
    management_test_atomic_snapshot(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_management_test_audit_rollback_and_idempotent_read_snapshot() {
    management_test_atomic_snapshot(&database(true).await).await;
}

async fn queue_observation_owned_read(db: &TestDatabase) {
    use std::time::Duration;
    start(db);
    let settings = configure(db).await;
    let current = event(10);
    OperationsRepository::apply_event(
        &db.runtime(),
        current.clone(),
        None,
        vec![notice(
            20,
            &current,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    let runtime = db.runtime();
    let observe = || {
        OperationsRepository::queue_observation_with_budget(
            &runtime,
            OperationsReadBudget::default(),
        )
    };
    let first = observe().await.unwrap();
    assert_eq!(
        first.queue,
        NotificationQueueState {
            pending: 1,
            dispatching: 0
        }
    );
    assert_eq!(first.oldest_pending_created_at_ms, Some(0));
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    let active = observe().await.unwrap();
    assert_eq!(
        active.queue,
        NotificationQueueState {
            pending: 1,
            dispatching: 1
        }
    );
    assert_eq!(active.oldest_pending_created_at_ms, Some(0));
    OperationsRepository::finish(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        DeliveryOutcome::Accepted,
        1,
        0,
        None,
    )
    .await
    .unwrap();
    let empty = observe().await.unwrap();
    assert_eq!(empty.queue, NotificationQueueState::default());
    assert_eq!(empty.oldest_pending_created_at_ms, None);
    let expired = OperationsReadBudget::new(Duration::ZERO);
    assert!(
        OperationsRepository::queue_observation_with_budget(&db.runtime(), expired)
            .await
            .is_err()
    );
    assert_eq!(
        observe().await.unwrap(),
        empty,
        "expired observation cannot poison the next connection"
    );
    assert_eq!(db.runtime().snapshot().active, 0);
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_queue_observation_owned_read,
    postgres17_queue_observation_owned_read,
    queue_observation_owned_read
);
