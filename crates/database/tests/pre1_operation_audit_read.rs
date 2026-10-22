use super::*;
use cyder_database::operation_audit::{OperationAuditCursor, OperationAuditFilters};

async fn execution(
    db: &TestDatabase,
    id: i64,
    target_id: i64,
    parent: Option<i64>,
    complete: bool,
) {
    let root = AuditedOperation::new(
        OperationId::new(id).unwrap(),
        actor(7, UserRole::Admin),
        OperationKind::ProviderCheck,
        OperationTarget::Provider { id: target_id },
        AuditSummary::Execution {},
        100,
        None,
        OperationLinks {
            parent_operation_id: parent.map(|v| OperationId::new(v).unwrap()),
            request_id: None,
        },
    )
    .unwrap();
    let start = OperationStage::first(
        &root,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(&db.runtime(), root.clone(), start.clone())
        .await
        .unwrap();
    if complete {
        let request = (id == 20000).then(|| {
            cyder_domain::request_evidence::RequestRecordId::parse(
                "7ff03923-1d4d-46df-9b84-70d3e5a4aaf8",
            )
            .unwrap()
        });
        let end = start
            .follow(
                OperationPhase::Succeeded,
                OperationResult::Completed,
                101,
                request,
            )
            .unwrap();
        OperationAuditRepository::record_stage(&db.runtime(), root, end)
            .await
            .unwrap();
    }
}
async fn denied(db: &TestDatabase, id: i64, actor_id: i64, role: UserRole, kind: OperationKind) {
    let root = AuditedOperation::denied_attempt(
        OperationId::new(id).unwrap(),
        actor(actor_id, role),
        kind,
        OperationTarget::Unresolved {
            target_kind: kind.target_kind(),
            requested_id: Some(OperationId::new(actor_id).unwrap()),
        },
        AuditSummary::Attempt {},
        101,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let stage = OperationStage::first(
        &root,
        OperationPhase::Denied,
        OperationResult::Forbidden,
        101,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(&db.runtime(), root, stage)
        .await
        .unwrap();
}
async fn contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    let manager = OperationReadScope::from_verified_actor(actor(8, UserRole::Manager));
    let admin = OperationReadScope::from_verified_actor(actor(7, UserRole::Admin));
    for id in 20000..20105 {
        execution(db, id, id, None, true).await;
    }
    for (id, kind) in [
        (21000, OperationKind::UserWalletAdjust),
        (21001, OperationKind::UserCreate),
        (21002, OperationKind::NotificationSettingsUpdate),
    ] {
        denied(db, id, 13, UserRole::Admin, kind).await;
    }
    denied(
        db,
        21100,
        8,
        UserRole::Manager,
        OperationKind::SelfTotpEnroll,
    )
    .await;
    denied(
        db,
        21101,
        9,
        UserRole::Manager,
        OperationKind::SelfTotpEnroll,
    )
    .await;
    denied(db, 21102, 7, UserRole::Admin, OperationKind::SelfTotpEnroll).await;
    execution(db, 22000, 20000, Some(21000), false).await;
    execution(db, 22001, 20000, Some(20000), false).await;
    let filters = OperationAuditFilters {
        kind: Some(OperationKind::ProviderCheck),
        ..Default::default()
    };
    let first = OperationAuditRepository::list(&rt, manager.clone(), filters.clone(), None, 50)
        .await
        .unwrap();
    assert_eq!(first.total, 107);
    assert_eq!(first.items.len(), 50);
    assert_eq!(first.items[0].id.get(), 22001);
    let second = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        filters.clone(),
        Some(OperationAuditCursor::decode(first.next_cursor.as_ref().unwrap()).unwrap()),
        50,
    )
    .await
    .unwrap();
    let third = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        filters.clone(),
        Some(OperationAuditCursor::decode(second.next_cursor.as_ref().unwrap()).unwrap()),
        50,
    )
    .await
    .unwrap();
    assert_eq!(third.items.len(), 7);
    assert!(third.next_cursor.is_none());
    assert_eq!(
        first
            .items
            .into_iter()
            .chain(second.items)
            .chain(third.items)
            .map(|v| v.id.get())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        107
    );
    let full = OperationAuditRepository::list(
        &rt,
        admin.clone(),
        OperationAuditFilters::default(),
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(full.total, 113);
    let manager_full = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters::default(),
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(manager_full.total, 108);
    assert_eq!(manager_full.items.len(), 100);
    for id in [21000, 21001, 21002, 21101, 21102, 99999] {
        assert!(
            OperationAuditRepository::detail(&rt, manager.clone(), OperationId::new(id).unwrap())
                .await
                .unwrap()
                .is_none()
        );
    }
    let own =
        OperationAuditRepository::detail(&rt, manager.clone(), OperationId::new(21100).unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(own.record.actor.user_id(), 8);
    let linked =
        OperationAuditRepository::detail(&rt, manager.clone(), OperationId::new(22000).unwrap())
            .await
            .unwrap()
            .unwrap();
    assert!(linked.record.links.parent_operation_id.is_none());
    let linked =
        OperationAuditRepository::detail(&rt, admin.clone(), OperationId::new(22000).unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        linked.record.links.parent_operation_id.unwrap().get(),
        21000
    );
    let parent =
        OperationAuditRepository::detail(&rt, manager.clone(), OperationId::new(20000).unwrap())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(parent.children_count, 1);
    for f in [
        OperationAuditFilters {
            parent_operation_id: Some(OperationId::new(21000).unwrap()),
            ..Default::default()
        },
        OperationAuditFilters {
            actor_user_id: Some(13),
            ..Default::default()
        },
        OperationAuditFilters {
            kind: Some(OperationKind::NotificationSettingsUpdate),
            ..Default::default()
        },
        OperationAuditFilters {
            kind: Some(OperationKind::UserWalletAdjust),
            ..Default::default()
        },
    ] {
        let page = OperationAuditRepository::list(&rt, manager.clone(), f.clone(), None, 50)
            .await
            .unwrap();
        assert_eq!(page.total, 0);
        assert!(page.items.is_empty());
        let options = OperationAuditRepository::options(&rt, manager.clone(), f)
            .await
            .unwrap();
        assert!(
            options.actors.is_empty() && options.targets.is_empty() && options.kinds.is_empty()
        );
    }
    let options =
        OperationAuditRepository::options(&rt, manager.clone(), OperationAuditFilters::default())
            .await
            .unwrap();
    assert_eq!(
        options.actors.iter().map(|v| v.user_id).collect::<Vec<_>>(),
        [7, 8]
    );
    assert!(options.targets_truncated);
    assert_eq!(options.targets.len(), 100);
    assert!(!options.kinds.contains(&OperationKind::UserWalletAdjust));
    assert_eq!(options.kinds.len(), 2);
    let target = OperationAuditFilters::decode_target(&options.targets[0].value).unwrap();
    let target_page = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters {
            target: Some(target),
            ..Default::default()
        },
        None,
        100,
    )
    .await
    .unwrap();
    assert!(target_page.total > 0);
    let phase = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters {
            phase: Some(OperationPhase::Started),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(phase.total, 2);
    let denied = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters {
            result: Some(OperationResult::Forbidden),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(denied.total, 1);
    assert_eq!(denied.items[0].id.get(), 21100);
    let request = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters {
            request_id: Some(
                cyder_domain::request_evidence::RequestRecordId::parse(
                    "7ff03923-1d4d-46df-9b84-70d3e5a4aaf8",
                )
                .unwrap(),
            ),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(request.total, 1);
    assert_eq!(request.items[0].id.get(), 20000);
    let exclusive = OperationAuditRepository::list(
        &rt,
        manager.clone(),
        OperationAuditFilters {
            from_ms: Some(101),
            to_ms: Some(102),
            ..Default::default()
        },
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(exclusive.total, 1);
    assert_eq!(exclusive.items[0].id.get(), 21100);
    assert!(
        OperationAuditRepository::list(
            &rt,
            manager.clone(),
            OperationAuditFilters::default(),
            None,
            101
        )
        .await
        .is_err()
    );
    assert!(
        OperationAuditRepository::list(
            &rt,
            manager.clone(),
            OperationAuditFilters {
                from_ms: Some(101),
                to_ms: Some(100),
                ..Default::default()
            },
            None,
            50
        )
        .await
        .is_err()
    );
    assert!(OperationAuditCursor::decode("not-a-cursor").is_err());
    assert!(OperationAuditFilters::decode_target("secret-in-a-target").is_err());
    rt.close_and_drain().await;
}
#[tokio::test]
async fn sqlite_read_scope_filters_counts_options_links_and_stable_cursor_precede_payloads() {
    contract(&TestDatabase::new_sqlite_source16_default("audit-permission-reads.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_read_scope_filters_counts_options_links_and_stable_cursor_precede_payloads() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
