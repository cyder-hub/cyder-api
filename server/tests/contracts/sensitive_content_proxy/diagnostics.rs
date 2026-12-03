//! Formal diagnostics bypass personal policy, which still governs ordinary requests.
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
) {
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
    assert_pre_dispatch(
        router,
        state,
        db,
        capture,
        "diagnostic-template-policy",
        conversation(MODEL, "Reply with exactly DIAGNOSTIC_OK."),
        "SENSITIVE_CONTENT_BLOCKED",
    )
    .await;
    *capture.reply.lock().unwrap() = Reply::Json(json!({
        "id":"synthetic-diagnostic","object":"chat.completion","created":1,"model":"upstream-synthetic",
        "choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}
    }));
    let path = "/api/admin/provider/100/diagnostics/plan";
    let selection = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":110});
    let preview = manager(router, Method::POST, path, admin, selection.clone()).await;
    assert!(preview.get("consumer").is_none());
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
    assert_eq!(executed["result"]["status"], "SUCCEEDED", "{executed}");
    assert_eq!(capture.requests.lock().unwrap().len(), before + 1);
    let ids = executed["result"]["request_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 1);
    state.flush_request_records().await;
    let request_id = ids[0].as_str().unwrap();
    let summary =
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            database,
            request_id.into(),
        )
        .await
        .unwrap();
    assert!(summary.is_none());
    let me = manager(router, Method::GET, "/api/me", admin, Value::Null).await;
    let actor_id = me["user_id"].as_i64().unwrap();
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let count = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record WHERE request_id=$1 AND user_id=$2 AND api_key_id IS NULL AND api_key_credential_id IS NULL AND request_source='ADMIN_DIAGNOSTIC'")
        .bind::<diesel::sql_types::Text,_>(request_id)
        .bind::<diesel::sql_types::BigInt,_>(actor_id)
        .get_result::<CountRow>(&mut connection).unwrap().value;
    assert_eq!(count, 1);
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_schema WHERE type='table' AND name='request_diagnostic_context'")
            .get_result::<CountRow>(&mut connection)
            .unwrap()
            .value,
        0,
        "formal protection does not recreate persistent diagnostic context"
    );
}
