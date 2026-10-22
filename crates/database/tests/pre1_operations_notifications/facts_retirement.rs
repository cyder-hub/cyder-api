use super::*;

fn retired_keys() -> Vec<EventKey> {
    let mut keys = vec![];
    for owner in [
        OperationsOwner::MetricsReconciliation,
        OperationsOwner::CostAnalysisReconciliation,
    ] {
        for rule in [RuleKind::OwnerFailure, RuleKind::PersistentBacklog] {
            keys.push(EventKey {
                rule,
                scope: EventScope::Owner { owner },
            });
        }
    }
    keys.push(EventKey {
        rule: RuleKind::CostCompleteness,
        scope: EventScope::CostGap {
            category: CostGapKind::PendingProjection,
        },
    });
    keys.push(EventKey {
        rule: RuleKind::CostCompleteness,
        scope: EventScope::CostGap {
            category: CostGapKind::MissingFx,
        },
    });
    keys
}
async fn retirement(db: &TestDatabase) {
    retirement_case(db, false).await;
}
async fn retirement_case(db: &TestDatabase, fx_dispatching: bool) {
    start(db);
    let configured = configure(db).await;
    let revision = configured.settings.revision;
    // Create historical jobs with the old contract, then install its exact
    // persisted retired event shape. New admission must never create these.
    for id in 10..16 {
        let value = event(id);
        OperationsRepository::apply_event(
            &db.runtime(),
            value.clone(),
            None,
            vec![notice(id + 100, &value, revision, NotificationPhase::First)],
            None,
            0,
        )
        .await
        .unwrap();
    }
    let retry = OperationsRepository::claim(&db.runtime(), AttemptId::new(300).unwrap(), 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retry.job.id().get(), 110);
    OperationsRepository::finish(
        &db.runtime(),
        retry.job.id(),
        retry.attempt_id,
        DeliveryOutcome::Unknown,
        1,
        0,
        None,
    )
    .await
    .unwrap();
    let dispatch = OperationsRepository::claim(&db.runtime(), AttemptId::new(301).unwrap(), 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dispatch.job.id().get(), 111);
    let mut keys = retired_keys();
    if fx_dispatching {
        keys.swap(1, 5);
    }
    let mut legacy = configured.clone();
    legacy.settings.rules = keys
        .iter()
        .map(|key| RuleConfig::default_for(key.rule, key.scope).unwrap())
        .collect();
    // Only the fixture installs pre-upgrade saved settings; production does
    // not rewrite them during retirement.
    db.execute_batch(format!(
        "UPDATE operations_notification_settings SET settings_payload='{}' WHERE id=1;",
        serde_json::to_string(&legacy.settings)
            .unwrap()
            .replace('\'', "''")
    ))
    .await
    .unwrap();
    for (id, key) in (10..16).zip(&keys) {
        let value = OperationsEvent::active(
            EventId::new(id).unwrap(),
            *key,
            EventEvidence {
                affected_count: 3,
                window_start_ms: 0,
                window_end_ms: 0,
                sample_requests: vec![],
            },
            false,
            0,
        )
        .unwrap();
        db.execute_batch(format!(
            "UPDATE operations_event SET event_key='{}',event_payload='{}' WHERE id={id};",
            serde_json::to_string(key).unwrap().replace('\'', "''"),
            serde_json::to_string(&value).unwrap().replace('\'', "''")
        ))
        .await
        .unwrap();
    }
    let saved = rows(
        db,
        "SELECT settings_payload AS value FROM operations_notification_settings WHERE id=1",
    );
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        legacy
    );
    let before_finance = native_finance(db);
    // Fence is effective while all six events are still ACTIVE.
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(302).unwrap(), 2)
            .await
            .unwrap()
            .is_none()
    );
    for id in 112..116 {
        assert_eq!(
            OperationsRepository::job(&db.runtime(), NotificationId::new(id).unwrap())
                .await
                .unwrap()
                .state(),
            DeliveryState::Cancelled
        );
    }
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(110).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::RetryPending
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(111).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    let before_gate = OperationsRepository::queue(&db.runtime()).await.unwrap();
    let stored = OperationsRepository::event(&db.runtime(), EventId::new(10).unwrap())
        .await
        .unwrap();
    let mut closed = stored.event.clone();
    closed.close_by_configuration(3).unwrap();
    fail_trigger(db, "operations_event_stage", "INSERT").await;
    assert!(
        OperationsRepository::apply_event(
            &db.runtime(),
            closed.clone(),
            Some(stored.row_revision),
            vec![],
            None,
            3
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::event(&db.runtime(), stored.event.id())
            .await
            .unwrap(),
        stored
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        before_gate
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(110).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::RetryPending
    );
    drop_trigger(db, "operations_event_stage").await;
    for id in 10..16 {
        let stored = OperationsRepository::event(&db.runtime(), EventId::new(id).unwrap())
            .await
            .unwrap();
        let mut closed = stored.event;
        closed.close_by_configuration(3).unwrap();
        OperationsRepository::apply_event(
            &db.runtime(),
            closed,
            Some(stored.row_revision),
            vec![],
            None,
            3,
        )
        .await
        .unwrap();
        let history = OperationsRepository::event(&db.runtime(), EventId::new(id).unwrap())
            .await
            .unwrap();
        assert_eq!(
            history.event.lifecycle(),
            EventLifecycle::ClosedByConfiguration
        );
        assert_eq!(history.event.version().get(), 2);
    }
    assert_eq!(
        rows(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operations_event_stage WHERE lifecycle='CLOSED_BY_CONFIGURATION'"
        ),
        vec!["6"]
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), NotificationId::new(110).unwrap())
            .await
            .unwrap()
            .state(),
        DeliveryState::Cancelled
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), dispatch.job.id())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    // Unknown actual outcome remains recorded; it is never rewritten as unsent.
    OperationsRepository::finish(
        &db.runtime(),
        dispatch.job.id(),
        dispatch.attempt_id,
        DeliveryOutcome::Unknown,
        4,
        0,
        None,
    )
    .await
    .unwrap();
    assert!(
        OperationsRepository::claim(&db.runtime(), AttemptId::new(303).unwrap(), 100_000)
            .await
            .unwrap()
            .is_none()
    );
    let final_job = OperationsRepository::job(&db.runtime(), dispatch.job.id())
        .await
        .unwrap();
    assert_eq!(final_job.state(), DeliveryState::Cancelled);
    assert_eq!(final_job.last_outcome(), Some(DeliveryOutcome::Unknown));
    assert_eq!(
        rows(
            db,
            "SELECT outcome AS value FROM operations_notification_attempt WHERE id=301"
        ),
        vec!["UNKNOWN"]
    );
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        NotificationQueueState::default()
    );
    assert_eq!(
        rows(
            db,
            "SELECT settings_payload AS value FROM operations_notification_settings WHERE id=1"
        ),
        saved
    );
    assert_eq!(native_finance(db), before_finance);
    // Existing enabled legacy keys survive an unrelated update.
    let mut changed = legacy.clone();
    changed.settings.rules.push(
        RuleConfig::default_for(
            RuleKind::OwnerFailure,
            EventScope::Owner {
                owner: OperationsOwner::FxRateRefresh,
            },
        )
        .unwrap(),
    );
    let changed = OperationsRepository::update_settings(
        &db.runtime(),
        revision,
        changed,
        audit(401, 3, true, false),
    )
    .await
    .unwrap();
    assert_eq!(&changed.settings.rules[..6], &legacy.settings.rules);
    let mut disabled = changed.clone();
    disabled.settings.rules[0].enabled = false;
    disabled
        .settings
        .rules
        .iter_mut()
        .filter(|r| {
            matches!(
                r.scope,
                EventScope::CostGap {
                    category: CostGapKind::MissingFx
                }
            )
        })
        .for_each(|r| r.enabled = false);
    let disabled = OperationsRepository::update_settings(
        &db.runtime(),
        changed.settings.revision,
        disabled,
        audit(402, 4, true, false),
    )
    .await
    .unwrap();
    let mut reenabled = disabled.clone();
    reenabled.settings.rules[0].enabled = true;
    assert!(
        OperationsRepository::update_settings(
            &db.runtime(),
            disabled.settings.revision,
            reenabled,
            audit(403, 5, true, false)
        )
        .await
        .is_err()
    );
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        disabled
    );
    assert!(
        OperationsEvidenceRepository::cost_snapshot_with_budget(
            &db.runtime(),
            CostGapKind::PendingProjection,
            4,
            OperationsReadBudget::default()
        )
        .await
        .is_err()
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_retired_facts_rules_close_atomically_and_fence_legacy_delivery() {
    retirement(&database(false).await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_retired_facts_rules_close_atomically_and_fence_legacy_delivery() {
    retirement(&database(true).await).await;
}

#[tokio::test]
async fn sqlite_missing_fx_dispatch_outcome_remains_unknown_before_retired_retry_cancellation() {
    retirement_case(&database(false).await, true).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 fixture"]
async fn postgres17_missing_fx_dispatch_outcome_remains_unknown_before_retired_retry_cancellation()
{
    retirement_case(&database(true).await, true).await;
}

async fn missing_fx_late_close(db: &TestDatabase) {
    start(db);
    let settings = configure(db).await;
    for id in 1000..1500 {
        OperationsRepository::apply_event(db, event(id), None, vec![], None, 0)
            .await
            .unwrap();
    }
    let value = event(2000);
    OperationsRepository::apply_event(
        db,
        value.clone(),
        None,
        vec![notice(
            3000,
            &value,
            settings.settings.revision,
            NotificationPhase::First,
        )],
        None,
        0,
    )
    .await
    .unwrap();
    let key = EventKey {
        rule: RuleKind::CostCompleteness,
        scope: EventScope::CostGap {
            category: CostGapKind::MissingFx,
        },
    };
    let historic =
        OperationsEvent::active(value.id(), key, value.evidence().clone(), false, 0).unwrap();
    db.execute_batch(format!(
        "UPDATE operations_event SET event_key='{}',event_payload='{}' WHERE id=2000",
        serde_json::to_string(&key).unwrap().replace('\'', "''"),
        serde_json::to_string(&historic)
            .unwrap()
            .replace('\'', "''")
    ))
    .await
    .unwrap();
    let first =
        OperationsRepository::active_page_with_budget(db, 0, OperationsReadBudget::default())
            .await
            .unwrap();
    assert_eq!(first.len(), 500);
    assert!(!first.iter().any(|x| x.stored.event.id() == value.id()));
    let before = OperationsRepository::job(db, NotificationId::new(3000).unwrap())
        .await
        .unwrap();
    assert!(
        OperationsRepository::claim(db, AttemptId::new(4000).unwrap(), 1)
            .await
            .unwrap()
            .is_none()
    );
    let after = OperationsRepository::job(db, NotificationId::new(3000).unwrap())
        .await
        .unwrap();
    assert_eq!(after.state(), DeliveryState::Cancelled);
    assert_eq!(after.key(), before.key());
    let mut before_payload = serde_json::to_value(&before).unwrap();
    let mut after_payload = serde_json::to_value(&after).unwrap();
    for payload in [&mut before_payload, &mut after_payload] {
        payload.as_object_mut().unwrap().remove("state");
        payload.as_object_mut().unwrap().remove("terminal_at_ms");
    }
    assert_eq!(
        after_payload, before_payload,
        "retirement changes lifecycle only; frozen target and payload stay unchanged"
    );
    assert_eq!(
        OperationsRepository::event(db, value.id())
            .await
            .unwrap()
            .event
            .lifecycle(),
        EventLifecycle::Active
    );
    assert!(
        rows(
            db,
            "SELECT CAST(id AS TEXT) AS value FROM operations_notification_attempt"
        )
        .is_empty()
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_missing_fx_claim_fence_precedes_the_next_close_page() {
    missing_fx_late_close(&database(false).await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 fixture"]
async fn postgres17_missing_fx_claim_fence_precedes_the_next_close_page() {
    missing_fx_late_close(&database(true).await).await;
}
