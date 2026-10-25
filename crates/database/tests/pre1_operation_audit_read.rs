use super::*;
use cyder_database::operation_audit::{
    OperationAuditCursor, OperationAuditFilters, OperationAuditRepository,
};
use cyder_domain::operation_audit::{
    OperationReadScope,
    records::{EntityId as OperationId, OperationKind},
};

async fn contract(db: &TestDatabase) {
    current(db).await;
    for id in 20000..20105 {
        OperationRecordRepository::insert(db, record(id, 100, id))
            .await
            .unwrap();
    }
    let manager = OperationReadScope::from_verified_actor(actor(8, UserRole::Manager));
    let admin = OperationReadScope::from_verified_actor(actor(7, UserRole::Admin));
    let filters = OperationAuditFilters {
        kind: Some(OperationKind::ProviderCreate),
        ..Default::default()
    };
    let first = OperationAuditRepository::list(db, manager.clone(), filters.clone(), None, 50)
        .await
        .unwrap();
    assert_eq!(first.total, 105);
    assert_eq!(first.items.len(), 50);
    assert_eq!(first.items[0].id.get(), 20104);
    let second = OperationAuditRepository::list(
        db,
        manager.clone(),
        filters.clone(),
        Some(OperationAuditCursor::decode(first.next_cursor.as_ref().unwrap()).unwrap()),
        50,
    )
    .await
    .unwrap();
    let third = OperationAuditRepository::list(
        db,
        manager.clone(),
        filters,
        Some(OperationAuditCursor::decode(second.next_cursor.as_ref().unwrap()).unwrap()),
        50,
    )
    .await
    .unwrap();
    assert_eq!(third.items.len(), 5);
    assert!(third.next_cursor.is_none());
    assert_eq!(
        first
            .items
            .into_iter()
            .chain(second.items)
            .chain(third.items)
            .map(|r| r.id.get())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        105
    );
    assert_eq!(
        OperationAuditRepository::list(db, admin, OperationAuditFilters::default(), None, 100)
            .await
            .unwrap()
            .total,
        105
    );
    assert!(
        OperationAuditRepository::detail(db, manager.clone(), OperationId::new(20000).unwrap())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        OperationAuditRepository::detail(db, manager.clone(), OperationId::new(99999).unwrap())
            .await
            .unwrap()
            .is_none()
    );
    let options =
        OperationAuditRepository::options(db, manager.clone(), OperationAuditFilters::default())
            .await
            .unwrap();
    assert!(options.kinds.contains(&OperationKind::ProviderCreate));
    assert!(
        OperationAuditRepository::list(db, manager, OperationAuditFilters::default(), None, 101)
            .await
            .is_err()
    );
    assert!(OperationAuditCursor::decode("not-a-cursor").is_err());
    db.runtime().close_and_drain().await;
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
