use super::*;
use axum::Json;
use diesel::{
    Connection, QueryableByName, RunQueryDsl, connection::SimpleConnection, sql_types::Text,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(url: &str, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<Row>(&mut diesel::SqliteConnection::establish(url).unwrap())
        .unwrap()
        .into_iter()
        .map(|row| row.value)
        .collect()
}
fn execute(url: &str, sql: &str) {
    diesel::SqliteConnection::establish(url)
        .unwrap()
        .batch_execute(sql)
        .unwrap();
}
// Full rows of the actual immutable source/financial tables, including nulls
// and binary evidence. Only isolated fixture-derived projections are repaired.
fn source_snapshot(url: &str) -> Vec<Vec<String>> {
    ["request_record","request_record_data","request_record_tool","request_artifact","credit_transaction","credit_adjustment_receipt","fx_rate_fact"].into_iter().map(|table| {
        let columns=rows(url,&format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"));
        assert!(!columns.is_empty());
        let fields=columns.iter().map(|column|format!("'{column}',CASE WHEN typeof(\"{column}\")='blob' THEN hex(\"{column}\") ELSE \"{column}\" END")).collect::<Vec<_>>().join(",");
        rows(url,&format!("SELECT json_object({fields}) AS value FROM {table} ORDER BY value"))
    }).collect()
}
async fn call(router: &Router, token: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, value) = send(router, request(method, path, Some(token), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value["data"].clone()
}
pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    admin: &str,
    manager: &str,
    ordinary: &str,
    owner: i64,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let reject = Arc::new(AtomicBool::new(false));
    let blocking = Arc::new(AtomicBool::new(false));
    let reached = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let upstream=Router::new().fallback({
        let url=url.to_owned();let calls=Arc::clone(&calls);let reject=Arc::clone(&reject);let blocking=Arc::clone(&blocking);let reached=Arc::clone(&reached);let release=Arc::clone(&release);
        move |Json(_):Json<Value>| {let url=url.clone();let calls=calls.clone();let reject=reject.clone();let blocking=blocking.clone();let reached=reached.clone();let release=release.clone();async move {
            provider::assert_no_logs(&url);
            calls.fetch_add(1,Ordering::SeqCst);
            if blocking.load(Ordering::SeqCst) {reached.notify_one();release.notified().await;}
            if reject.load(Ordering::SeqCst) {(StatusCode::BAD_GATEWAY,Json(json!({"error":{"message":"private-upstream-failure","type":"upstream_error"}})))}
            else {(StatusCode::OK,Json(json!({"id":"execution-fixture","object":"chat.completion","created":1,"model":"audit-execution-model","choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}})))}
        }}
    });
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let created=call(router,manager,Method::POST,"/api/admin/provider",json!({"provider_key":"external-audit-provider","name":"private-external-name","channel_type":"OPENAI_COMPATIBLE","channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}})).await;
    let pid = created["id"].as_i64().unwrap();
    let credential = call(
        router,
        manager,
        Method::POST,
        &format!("/api/admin/provider/{pid}/credentials"),
        json!({"api_key":"private-external-upstream-secret"}),
    )
    .await;
    let cid = credential["id"].as_i64().unwrap();
    let model=call(router,manager,Method::POST,"/api/admin/model",json!({"provider_id":pid,"public_name":"external-audit-model","upstream_model_name":"audit-execution-model","capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]})).await;
    let mid = model["id"].as_i64().unwrap();
    // Task 10 installed the ordinary User's actual ALLOW group; this personal
    // credential inherits that User's authorization and shared ownership.
    let issued = call(
        router,
        ordinary,
        Method::POST,
        "/api/me/keys",
        json!({"name":"external-audit-consumer","expires_at":null}),
    )
    .await;
    let kid = issued["key"]["id"].as_i64().unwrap();
    let settings_path = "/api/admin/model-diagnostics/settings";
    let (settings_status, settings_response) = send(
        router,
        request(Method::GET, settings_path, Some(admin), None),
    )
    .await;
    assert_eq!(settings_status, StatusCode::OK, "{settings_response}");
    let current = settings_response["data"].clone();
    let (manager_read, manager_settings) = send(
        router,
        request(Method::GET, settings_path, Some(manager), None),
    )
    .await;
    assert_eq!(manager_read, StatusCode::OK, "{manager_settings}");
    assert_eq!(manager_settings["data"], current);
    assert_eq!(
        send(
            router,
            request(Method::GET, settings_path, Some(ordinary), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    for path in [
        format!("/api/admin/user/{owner}/keys"),
        format!("/api/admin/user/{owner}/keys/{kid}"),
        format!("/api/admin/user/keys/{kid}/owner"),
    ] {
        assert_eq!(
            send(router, request(Method::GET, &path, Some(manager), None))
                .await
                .0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }

    let selector = json!({"expected_revision":current["revision"],"default_api_key_id":kid});
    assert_eq!(
        send(
            router,
            request(
                Method::PUT,
                settings_path,
                Some(manager),
                Some(selector.clone())
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    provider::assert_no_logs(url);
    execute(
        url,
        "CREATE TRIGGER diagnostic_settings_insert_fault BEFORE INSERT ON system_setting WHEN NEW.setting_key='diagnostic.consumer_key_id' BEGIN SELECT RAISE(ABORT,'synthetic settings write failure'); END; CREATE TRIGGER diagnostic_settings_update_fault BEFORE UPDATE ON system_setting WHEN NEW.setting_key='diagnostic.consumer_key_id' BEGIN SELECT RAISE(ABORT,'synthetic settings write failure'); END;",
    );
    assert_ne!(
        send(
            router,
            request(
                Method::PUT,
                settings_path,
                Some(admin),
                Some(selector.clone())
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    execute(
        url,
        "DROP TRIGGER diagnostic_settings_insert_fault; DROP TRIGGER diagnostic_settings_update_fault;",
    );
    assert_eq!(
        send(
            router,
            request(Method::GET, settings_path, Some(admin), None)
        )
        .await
        .1["data"],
        current
    );
    provider::assert_no_logs(url);
    let selected = call(router, admin, Method::PUT, settings_path, selector).await;
    assert_eq!(selected["default_api_key_id"], kid);
    assert_eq!(
        selected["revision"].as_i64().unwrap(),
        current["revision"].as_i64().unwrap() + 1
    );
    let plan_path = format!("/api/admin/provider/{pid}/diagnostics/plan");
    let mut plan_body = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":mid,"provider_credential_id":cid});
    let calls_before_prepare = calls.load(Ordering::SeqCst);
    let preview = call(router, manager, Method::POST, &plan_path, plan_body.clone()).await;
    plan_body["intent"] = json!("PREPARE");
    plan_body["preview_fingerprint"] = preview["fingerprint"].clone();
    let prepared = call(router, manager, Method::POST, &plan_path, plan_body).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        calls_before_prepare,
        "preview and prepare do not execute"
    );
    provider::assert_no_logs(url);
    let item = prepared["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["executable"] == true)
        .unwrap();
    let formal = json!({"execution_credential":item["execution_credential"]});
    let execute_path = format!("/api/admin/provider/{pid}/diagnostics/execute");
    let check_path = format!("/api/admin/provider/{pid}/check");
    let saved_check = json!({"model_id":mid,"provider_credential_id":cid});
    let temporary = json!({"draft_model":{"upstream_model_name":"audit-execution-model"},"provider_credential":"private-temporary-credential"});
    // The ordinary authorization and real request/financial path remain active
    // while independent operation log storage is unavailable.
    state.flush_request_records().await;
    let source_before = source_snapshot(url);
    let before_requests=rows(url,&format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE provider_id={pid} AND user_id={owner}"))[0].parse::<i64>().unwrap();
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                &check_path,
                Some(ordinary),
                Some(temporary.clone())
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let result = call(router, manager, Method::POST, &execute_path, formal).await;
    assert_eq!(result["result"]["status"], "SUCCEEDED", "{result}");
    let saved = call(router, manager, Method::POST, &check_path, saved_check).await;
    assert_eq!(saved["success"], true, "{saved}");
    state.flush_request_records().await;
    let saved_requests = rows(
        url,
        &format!(
            "SELECT request_id AS value FROM request_record WHERE provider_id={pid} AND user_id={owner} ORDER BY record_id"
        ),
    );
    assert_eq!(
        saved_requests.len() as i64,
        before_requests + 2,
        "formal/check calls retain actual consumer-owned facts"
    );
    assert_eq!(
        result["result"]["persistence_statuses"],
        json!(["INSERTED"])
    );
    assert_eq!(result["result"]["billing_confirmed"], true);
    assert_eq!(
        rows(
            url,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id={pid} AND r.user_id={owner} AND d.record_format_version=24 AND d.request_transform_status='PASSTHROUGH' AND d.response_transform_status='PASSTHROUGH'"
            )
        ),
        ["2"],
        "native formal HTTP observes actual independent sides and V24",
    );
    assert_eq!(
        rows(
            url,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE provider_id={pid} AND user_id={owner} AND request_source='ADMIN_DIAGNOSTIC'"
            )
        ),
        ["2"]
    );
    provider::assert_no_logs(url);
    let source_after_formal = source_snapshot(url);
    assert_ne!(
        source_before, source_after_formal,
        "formal paths retain actual request and billing evidence"
    );
    assert_eq!(
        call(
            router,
            manager,
            Method::POST,
            &check_path,
            temporary.clone()
        )
        .await["success"],
        true
    );
    reject.store(true, Ordering::SeqCst);
    let failed = send(
        router,
        request(
            Method::POST,
            &check_path,
            Some(manager),
            Some(temporary.clone()),
        ),
    )
    .await;
    assert_eq!(failed.0, StatusCode::BAD_REQUEST, "{}", failed.1);
    provider::assert_no_logs(url);
    reject.store(false, Ordering::SeqCst);
    assert_eq!(
        source_snapshot(url),
        source_after_formal,
        "temporary checks do not create request or financial evidence"
    );
    // An unavailable result store must not re-execute or change the check result.
    let before_calls = calls.load(Ordering::SeqCst);
    assert_eq!(
        call(
            router,
            manager,
            Method::POST,
            &check_path,
            temporary.clone()
        )
        .await["success"],
        true
    );
    assert_eq!(calls.load(Ordering::SeqCst), before_calls + 1);
    provider::assert_no_logs(url);
    blocking.store(true, Ordering::SeqCst);
    let req = request(Method::POST, &check_path, Some(manager), Some(temporary));
    let task_router = router.clone();
    let task = tokio::spawn(async move { task_router.oneshot(req).await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), reached.notified())
        .await
        .unwrap();
    let cancelled_calls = calls.load(Ordering::SeqCst);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    release.notify_one();
    assert_eq!(calls.load(Ordering::SeqCst), cancelled_calls);
    provider::assert_no_logs(url);
    assert_eq!(source_snapshot(url), source_after_formal);
    let patch_path = format!("/api/admin/provider/{pid}/request-patches");
    let patch=call(router,manager,Method::POST,&patch_path,json!({"provider_id":pid,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/messages","operation":"SET","value_json":0}]})).await;
    let before_calls = calls.load(Ordering::SeqCst);
    let invalid=send(router,request(Method::POST,&check_path,Some(manager),Some(json!({"draft_model":{"upstream_model_name":"audit-execution-model"},"provider_credential":"private-temporary-credential"})))).await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST, "{}", invalid.1);
    assert_eq!(calls.load(Ordering::SeqCst), before_calls);
    provider::assert_no_logs(url);
    assert_eq!(source_snapshot(url), source_after_formal);
    let patch_id = patch["variant"]["id"].as_i64().unwrap();
    let removal = call(
        router,
        manager,
        Method::POST,
        &format!("{patch_path}/preview"),
        json!({"operation":"DELETE","variant_id":patch_id}),
    )
    .await;
    call(
        router,
        manager,
        Method::POST,
        &format!("{patch_path}/apply"),
        json!({"operation":"DELETE","variant_id":patch_id,"contract_version":removal["impact"]["contract_version"],"state_fingerprint":removal["state_fingerprint"]}),
    )
    .await;
    call(
        router,
        manager,
        Method::POST,
        "/api/admin/fx-rates/refresh",
        Value::Null,
    )
    .await;
    assert_eq!(source_snapshot(url), source_after_formal);
    provider::assert_no_logs(url);
    state.take_operation_actors_for_test();
    upstream_task.abort();
    let _ = upstream_task.await;
    let _ = database;
}
