use super::*;
use cyder_database::{
    TestDatabase,
    operation_audit::{OperationAuditFilters, OperationAuditRepository},
};
use cyder_domain::{
    operation_audit::OperationReadScope,
    user::{UserIdentity, UserRole},
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::Value;

fn actor(kind: OperationKind) -> VerifiedOperationActor {
    VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "operator").unwrap(),
        UserRole::Manager,
        kind.permission(),
    )
    .unwrap()
}
fn record(
    service: &Arc<OperationAuditService>,
    kind: OperationKind,
    id: Option<i64>,
) -> ResultRecord {
    ResultRecord::new(Arc::clone(service), &actor(kind), kind, id)
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(db: &TestDatabase) -> Vec<Value> {
    cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url()).unwrap()
        .load::<Row>("SELECT json_object('result',result,'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id")
        .unwrap().into_iter().map(|r|serde_json::from_str(&r.value).unwrap()).collect()
}

#[tokio::test]
async fn captured_commit_remains_applied_and_single_noop_is_not_recorded() {
    let db = TestDatabase::new_sqlite_default("native-captured-record.sqlite").await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let noop = record(&service, OperationKind::ProviderUpdate, Some(8));
    noop.committed.noop();
    noop.finish(None).await;
    assert!(rows(&db).is_empty());
    let applied = record(&service, OperationKind::ProviderUpdate, Some(8));
    applied.committed.applied(Some(8), || {
        Ok(Changes {
            fields: vec![FieldChange::Name(ValueChange {
                before: Some("old".into()),
                after: Some("new".into()),
            })],
            ..Default::default()
        })
    });
    applied
        .finish(Some(ResultFailure::Unknown(UnknownReason::CompletionLost)))
        .await;
    let row = rows(&db).pop().unwrap();
    assert_eq!(row["result"], "SUCCESS");
    assert_eq!(row["detail"].as_object().unwrap().len(), 1);
    assert_eq!(row["detail"]["content"]["kind"], "APPLIED");
    assert_eq!(
        row["detail"]["content"]["post_commit_failure"],
        "RESULT_READ_FAILED"
    );
    assert!(row["detail"]["content"].get("known_changes").is_none());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn unknown_is_written_once_without_changes_and_a_later_result_is_independent() {
    let db = TestDatabase::new_sqlite_default("native-unknown-record.sqlite").await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    record(&service, OperationKind::ProviderUpdate, Some(8))
        .finish(Some(ResultFailure::Unknown(
            UnknownReason::CommitUnconfirmed,
        )))
        .await;
    let before = rows(&db);
    assert_eq!(before.len(), 1);
    assert_eq!(
        before[0]["detail"]["content"],
        serde_json::json!({"kind":"UNKNOWN","reason":"COMMIT_UNCONFIRMED"})
    );
    record(&service, OperationKind::ProviderUpdate, Some(8))
        .finish(Some(ResultFailure::Failed(FailureReason::Conflict)))
        .await;
    let after = rows(&db);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0], before[0]);
    assert_eq!(after[1]["result"], "FAILED");
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn batch_kind_counts_keep_all_noop_success_and_unknown_precedence() {
    let db = TestDatabase::new_sqlite_default("native-batch-record.sqlite").await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let item = |id, outcome| {
        Ok(BatchItem {
            target: RecordTarget {
                kind: TargetKind::PhysicalModel,
                id: Some(EntityId::new(id).unwrap()),
            },
            unresolved_public_name: None,
            outcome,
        })
    };
    record(&service, OperationKind::ModelBatchUpdate, None)
        .finish_batch(vec![item(8, BatchItemOutcome::Noop)])
        .await;
    record(&service, OperationKind::ModelBatchUpdate, None)
        .finish_batch(vec![
            item(8, BatchItemOutcome::Noop),
            item(
                9,
                BatchItemOutcome::Unknown {
                    reason: UnknownReason::CompletionLost,
                },
            ),
        ])
        .await;
    let rows = rows(&db);
    assert_eq!(rows[0]["result"], "SUCCESS");
    assert_eq!(rows[1]["result"], "UNKNOWN");
    let wire = &rows[1]["detail"]["content"]["items"][1]["outcome"];
    assert_eq!(
        wire,
        &serde_json::json!({"kind":"UNKNOWN","reason":"COMPLETION_LOST"})
    );
    let page = OperationAuditRepository::list(
        &db,
        OperationReadScope::from_verified_actor(
            actor(OperationKind::ModelBatchUpdate).actor().clone(),
        ),
        OperationAuditFilters::default(),
        None,
        50,
    )
    .await
    .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.items[0].batch_counts.unwrap().unknown, 1);
    assert_eq!(page.items[0].batch_counts.unwrap().noop, 1);
    db.runtime().close_and_drain().await;
}
