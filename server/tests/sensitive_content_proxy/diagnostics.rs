//! A Manager initiates diagnostics, but the configured consumer User owns policy.
use super::*;

pub(super) async fn verify(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    capture: &Upstream,
    admin: &str,
    access: &str,
    revision: &mut i64,
    user: i64,
) {
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let key = diesel::sql_query(format!(
        "SELECT MIN(id) AS value FROM api_key WHERE user_id={user}"
    ))
    .get_result::<CountRow>(&mut connection)
    .unwrap()
    .value;
    drop(connection);
    manager(
        router,
        Method::PUT,
        "/api/admin/model-diagnostics/settings",
        admin,
        json!({"expected_revision":0,"default_api_key_id":key}),
    )
    .await;
    save_policy(
        router,
        access,
        revision,
        policy(vec![exact(
            "Reply with exactly",
            "DIAGNOSTIC_TARGET",
            RuleAction::Block,
        )]),
    )
    .await;
    let path = "/api/admin/provider/100/diagnostics/plan";
    let selection = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":110});
    let preview = manager(router, Method::POST, path, admin, selection.clone()).await;
    assert_eq!(preview["consumer"]["api_key_id"], key);
    let mut prepare = selection;
    prepare["intent"] = json!("PREPARE");
    prepare["preview_fingerprint"] = preview["fingerprint"].clone();
    let plan = manager(router, Method::POST, path, admin, prepare).await;
    let item = plan["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["case_id"] == "CONVERSATION_TEXT_NON_STREAMING")
        .unwrap();
    let before = capture.requests.lock().unwrap().len();
    let executed = manager(
        router,
        Method::POST,
        "/api/admin/provider/100/diagnostics/execute",
        admin,
        json!({"execution_credential":item["execution_credential"]}),
    )
    .await;
    assert_eq!(executed["result"]["status"], "FAILED", "{executed}");
    assert_eq!(
        executed["result"]["failure_code"], "SENSITIVE_CONTENT_BLOCKED",
        "{executed}"
    );
    assert_eq!(capture.requests.lock().unwrap().len(), before);
    let ids = executed["result"]["request_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 1);
    state.flush_request_records().await;
    let summary =
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            database,
            ids[0].as_str().unwrap().into(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.input().user_id, user);
    assert_eq!(summary.input().provider_id, Some(100));
    assert_eq!(summary.input().policy_revision, Some(*revision));
    assert_eq!(summary.input().replacements, 0);
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let count = diesel::sql_query(format!("SELECT COUNT(*) AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.request_id='{}' AND r.user_id={user} AND r.api_key_id={key} AND r.request_source='ADMIN_DIAGNOSTIC' AND d.record_format_version=24", ids[0].as_str().unwrap()))
        .get_result::<CountRow>(&mut connection).unwrap().value;
    assert_eq!(
        count, 1,
        "native diagnostic identity and protection must share one committed request"
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_schema WHERE type='table' AND name='request_diagnostic_context'")
            .get_result::<CountRow>(&mut connection)
            .unwrap()
            .value,
        0,
        "formal protection does not recreate persistent diagnostic context"
    );
}
