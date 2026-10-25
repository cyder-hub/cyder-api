use super::*;
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use sha2::{Digest, Sha256};
use std::io::Read;

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}
#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

fn operation_count(connection: &mut SqliteConnection) -> i64 {
    diesel::sql_query("SELECT COUNT(*) AS value FROM operation_audit")
        .get_result::<CountRow>(connection)
        .unwrap()
        .value
}

pub(super) async fn verify(router: &Router, admin: &str, db_url: &str, provider_id: i64) {
    let mut connection = SqliteConnection::establish(db_url).unwrap();
    connection
        .batch_execute("PRAGMA busy_timeout=5000")
        .unwrap();
    let id = diesel::sql_query("SELECT r.request_id AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id=$1 AND r.status='SUCCESS' AND r.upstream_request_sent_after_ms IS NOT NULL ORDER BY r.record_id LIMIT 1")
        .bind::<BigInt, _>(provider_id)
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    let list_path = format!("/api/admin/request-records/{id}/artifacts");
    let (status, list, _) = send(router, request(Method::GET, &list_path, Some(admin), None)).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let data = &list["data"];
    assert_eq!(data["record_format_version"], 23);
    assert_eq!(data["request_id"], id);
    let artifacts = data["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 4);
    assert!(
        artifacts
            .iter()
            .all(|a| a.get("last_verified_at").is_none())
    );
    let metadata = artifacts
        .iter()
        .find(|a| a["artifact_kind"] == "DOWNSTREAM_RESPONSE")
        .unwrap();
    assert_eq!(metadata["capture_outcome"], "COMPLETE");
    assert_eq!(metadata["object_state"], "PRESENT");
    assert_eq!(metadata["content_encoding"], "IDENTITY");
    let content_path = format!("{list_path}/downstream-response/content");
    let content_request = || {
        let mut value = request(Method::GET, &content_path, Some(admin), None);
        value
            .headers_mut()
            .insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
        value
    };

    let before_records = operation_count(&mut connection);
    let retired = diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='operation_audit_stage'")
        .get_result::<CountRow>(&mut connection).unwrap().value;
    assert_eq!(retired, 0);
    // Log failure cannot block an authorized, integrity-checked Artifact read.
    connection.batch_execute("CREATE TRIGGER phase2_artifact_audit_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic Artifact log failure'); END").unwrap();

    // The HTTP reader must verify PRESENT objects without a same-state write.
    // This trigger would reject the retired last-verified timestamp update.
    connection.batch_execute("CREATE TRIGGER phase2_artifact_no_same_state BEFORE UPDATE ON request_artifact WHEN NEW.object_state=OLD.object_state BEGIN SELECT RAISE(ABORT,'same-state Artifact write'); END").unwrap();
    let response = router.clone().oneshot(content_request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_ENCODING], "gzip");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(operation_count(&mut connection), before_records);
    let bytes = to_bytes(response.into_body(), RESPONSE_LIMIT_BYTES)
        .await
        .unwrap();
    assert_eq!(
        bytes.len() as u64,
        metadata["stored_size_bytes"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        metadata["object_sha256"]
    );
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(bytes.as_ref())
        .take((RESPONSE_LIMIT_BYTES + 1) as u64)
        .read_to_end(&mut decoded)
        .unwrap();
    assert!(decoded.len() <= RESPONSE_LIMIT_BYTES);
    assert_eq!(
        decoded.len() as u64,
        metadata["original_size_bytes"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&decoded)),
        metadata["content_sha256"]
    );
    let body: Value = serde_json::from_slice(&decoded).unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], "ok");
    assert_eq!(
        operation_count(&mut connection),
        before_records,
        "Artifact reads do not create selected operation results or stages"
    );
    connection
        .batch_execute("DROP TRIGGER phase2_artifact_audit_fault")
        .unwrap();
    connection
        .batch_execute("DROP TRIGGER phase2_artifact_no_same_state")
        .unwrap();
    let (status, after, _) =
        send(router, request(Method::GET, &list_path, Some(admin), None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        after["data"], *data,
        "verification cannot mutate captured metadata or state time"
    );
}
