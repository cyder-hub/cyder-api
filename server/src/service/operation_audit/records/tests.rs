use super::*;
use crate::{
    logging::{RequestObservationContext, TestEventObserver, with_request_observation_scope},
    proxy::ProxyRequestContext,
};
use cyder_database::{
    TestDatabase, operation_audit::OperationRecordWriteFault,
    system_setting::SystemSettingRepository,
};
use cyder_domain::{operation_audit::records::*, system_setting::SystemSettingKey};
use diesel::{QueryableByName, sql_types::Text};
use std::sync::Arc;

fn context() -> RecordContext {
    RecordContext {
        id: EntityId::new(91).unwrap(),
        occurred_at: 123,
        actor_user_id: EntityId::new(7).unwrap(),
        operation_kind: OperationKind::ProviderUpdate,
        target: RecordTarget {
            kind: TargetKind::Provider,
            id: Some(EntityId::new(8).unwrap()),
        },
    }
}
fn build() -> Result<Option<OperationRecord>, RecordError> {
    context().finish(SingleOutcome::Applied {
        changes: Changes {
            fields: vec![FieldChange::Name(ValueChange {
                before: Some("old".into()),
                after: Some("new".into()),
            })],
            ..Default::default()
        },
        post_commit_failure: None,
    })
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn values(db: &TestDatabase, sql: &str) -> Vec<String> {
    cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url())
        .unwrap()
        .load::<Row>(sql)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn observation() -> (Arc<RequestObservationContext>, TestEventObserver) {
    let observer = TestEventObserver::default();
    let request = ProxyRequestContext::from_headers(&axum::http::HeaderMap::new());
    (
        Arc::new(RequestObservationContext::with_test_observer(
            request.request_id,
            observer.clone(),
        )),
        observer,
    )
}

#[tokio::test]
async fn completed_result_has_one_row_at_business_time_and_noop_has_none() {
    let db = TestDatabase::new_sqlite_default("phase3-result-service.sqlite").await;
    let service = OperationAuditService::new(db.runtime());
    let (scope, observer) = observation();
    with_request_observation_scope(scope, async {
        service
            .record_result(|| context().finish(SingleOutcome::Noop))
            .await;
        assert_eq!(
            values(
                &db,
                "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
            ),
            ["0"]
        );
        service.record_result(build).await;
    })
    .await;
    assert!(observer.events().is_empty());
    assert_eq!(
        values(
            &db,
            "SELECT json_array(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id) AS value FROM operation_audit"
        ),
        ["[91,123,7,\"PROVIDER_UPDATE\",\"SUCCESS\",\"PROVIDER\",8]"]
    );
    db.runtime().close_and_drain().await;
}

#[derive(Clone, Copy)]
enum Failure {
    Construction,
    Serialization,
    Database,
}
async fn preserves_business_result(fault: Failure, reason: &str) {
    let db = TestDatabase::new_sqlite_default("phase3-result-service-failure.sqlite").await;
    let mut service = OperationAuditService::new(db.runtime());
    if matches!(fault, Failure::Serialization) {
        service.record_write_fault = OperationRecordWriteFault::Serialization;
    }
    if matches!(fault, Failure::Database) {
        db.execute_batch("CREATE TRIGGER phase3_record_fail BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'authorization=Bearer secret-canary-record'); END;").await.unwrap();
    }
    // A real, already committed business write. Record failure has no connection
    // to its transaction and cannot turn its result into an error or roll it back.
    let business_result=db.execute_batch("UPDATE system_setting SET value_json='7',revision=revision+1 WHERE setting_key='user.max_keys_per_user'").await.map(|_|"business accepted");
    let (scope, observer) = observation();
    with_request_observation_scope(scope,async {
        service.record_result(|| {
            if matches!(fault,Failure::Construction) {
                RecordDetail::decode(br#"{"schema_version":1,"content":{"kind":"FAILED","reason":"CONFLICT","authorization":"Bearer secret-canary-record"}}"#)?;
            }
            build()
        }).await;
    }).await;
    assert_eq!(business_result.unwrap(), "business accepted");
    assert_eq!(
        SystemSettingRepository::get(&db, SystemSettingKey::UserMaxKeysPerUser)
            .await
            .unwrap()
            .value()
            .canonical_json(),
        "7"
    );
    assert_eq!(
        values(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    let events = observer.events_for("operation_record.write_failed");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].level, StructuredEventLevel::Warning);
    assert_eq!(events[0].field("reason_code"), Some(reason));
    let rendered = format!("{events:?}");
    for forbidden in [
        "secret-canary-record",
        "authorization",
        "Bearer",
        "schema_version",
        "INSERT",
        "operation_audit_stage",
    ] {
        assert!(!rendered.contains(forbidden), "{rendered}");
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn invalid_secret_bearing_content_only_warns_after_the_business_commit() {
    preserves_business_result(Failure::Construction, "CONSTRUCTION").await;
}
#[tokio::test]
async fn serialization_failure_only_warns_after_the_business_commit() {
    preserves_business_result(Failure::Serialization, "SERIALIZATION").await;
}
#[tokio::test]
async fn real_database_failure_only_warns_without_leaking_its_message() {
    preserves_business_result(Failure::Database, "STORAGE").await;
}

#[tokio::test]
async fn invalid_actor_or_missing_success_target_is_not_saved_or_returned_to_business() {
    let db = TestDatabase::new_sqlite_default("phase3-invalid-result-service.sqlite").await;
    let service = OperationAuditService::new(db.runtime());
    let (scope, observer) = observation();
    with_request_observation_scope(scope, async {
        service
            .record_result(|| {
                EntityId::new(0)?;
                build()
            })
            .await;
        service
            .record_result(|| {
                let mut input = build()?.unwrap().into_input();
                input.target_id = None;
                OperationRecord::try_new(input).map(Some)
            })
            .await;
    })
    .await;
    assert_eq!(
        observer.events_for("operation_record.write_failed").len(),
        2
    );
    assert_eq!(
        values(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    db.runtime().close_and_drain().await;
}
