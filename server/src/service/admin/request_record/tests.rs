use super::*;
use cyder_database::{TestDatabase, request_record::success_record_fixture};

#[tokio::test]
async fn read_service_owns_record_queries_and_classifies_missing_artifact_context() {
    let database = TestDatabase::new_sqlite_default("request-record-read-service.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let request_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
    RequestRecordRepository::insert(&runtime, &success_record_fixture(request_id, 100))
        .await
        .expect("request record fixture should persist");
    let service = RequestRecordReadService::new(runtime);

    let page = service
        .list(RequestRecordListInput::default())
        .await
        .expect("list should load through the read service");
    assert_eq!(page.items.len(), 1);
    let detail = service
        .get(request_id)
        .await
        .expect("detail should load through the read service");
    let detail = serde_json::to_value(detail).expect("detail view should serialize");
    assert_eq!(detail["identity"]["request_id"], request_id);
    assert!(detail["usage_fact"].is_object());

    assert!(matches!(
        service
            .artifacts("3f1cc9e5-12f7-45eb-a020-71a0b742fef3")
            .await,
        Err(RequestArtifactListReadError::RecordNotFound)
    ));
}
