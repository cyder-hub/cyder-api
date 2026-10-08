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
fn external(url: &str) -> Vec<(Value, Vec<String>)> {
    provider::records(url)
        .into_iter()
        .filter(|(root, _)| root["id"] != 99901)
        .filter(|(root, _)| root["summary"]["kind"] == "EXECUTION")
        .filter(|(root, _)| {
            matches!(
                root["kind"].as_str(),
                Some(
                    "DIAGNOSTIC_EXECUTE"
                        | "PROVIDER_CHECK"
                        | "FX_REFRESH"
                        | "STATISTICS_RECONCILE"
                        | "STATISTICS_REPAIR"
                        | "COST_RECONCILE"
                        | "COST_USD_BACKFILL"
                )
            )
        })
        .collect()
}
// Full rows of the actual immutable source/financial tables, including nulls
// and binary evidence. Only isolated fixture-derived projections are repaired.
fn source_snapshot(url: &str) -> Vec<Vec<String>> {
    ["request_record","request_execution_component","request_usage_fact","request_usage_quantity","cost_fact","cost_component","cost_line","credit_settlement","credit_settlement_component","credit_transaction","credit_adjustment_receipt","fx_rate_fact"].into_iter().map(|table| {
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
async fn terminal(url: &str, id: &Value, phase: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if external(url).iter().any(|(root, phases)| {
                &root["id"] == id && phases.last().is_some_and(|last| last == phase)
            }) {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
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
            assert!(external(&url).iter().any(|(_,phases)|phases==&["STARTED"]),"durable admission must precede network execution");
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
    let current = send(
        router,
        request(Method::GET, settings_path, Some(admin), None),
    )
    .await
    .1["data"]
        .clone();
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
    let before_settings = provider::records(url).len();
    execute(
        url,
        "CREATE TRIGGER diagnostic_settings_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='COMMITTED' BEGIN SELECT RAISE(ABORT,'controlled settings audit fault'); END;",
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
    execute(url, "DROP TRIGGER diagnostic_settings_fault;");
    assert_eq!(
        send(
            router,
            request(Method::GET, settings_path, Some(admin), None)
        )
        .await
        .1["data"],
        current
    );
    assert!(
        !provider::records(url)[before_settings..]
            .iter()
            .any(|(_, phases)| phases.first().is_some_and(|phase| phase == "COMMITTED"))
    );
    let selected = call(router, admin, Method::PUT, settings_path, selector).await;
    let settings_record = provider::records(url)
        .into_iter()
        .rev()
        .find(|(root, phases)| {
            root["kind"] == "DIAGNOSTIC_SETTINGS_UPDATE"
                && phases.first().is_some_and(|phase| phase == "COMMITTED")
        })
        .unwrap();
    assert_eq!(settings_record.1, ["COMMITTED", "RUNTIME_SYNCHRONIZED"]);
    assert_eq!(settings_record.0["revision"], selected["revision"]);
    assert_eq!(settings_record.0["summary"]["consumer_key_id"], kid);
    let plan_path = format!("/api/admin/provider/{pid}/diagnostics/plan");
    let mut plan_body = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":mid,"provider_credential_id":cid});
    let before = provider::records(url).len();
    let preview = call(router, manager, Method::POST, &plan_path, plan_body.clone()).await;
    plan_body["intent"] = json!("PREPARE");
    plan_body["preview_fingerprint"] = preview["fingerprint"].clone();
    let prepared = call(router, manager, Method::POST, &plan_path, plan_body).await;
    assert_eq!(
        provider::records(url).len(),
        before,
        "preview and credential preparation do not execute commands"
    );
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
    // Every command loses admission before any network, derived-data or billing
    // effect when the durable STARTED append is unavailable.
    state.flush_request_records().await;
    let source_before = source_snapshot(url);
    let derived_before = rows(
        url,
        "SELECT CAST(request_record_id AS TEXT) AS value FROM metric_ingested_request_record ORDER BY request_record_id",
    );
    execute(
        url,
        "CREATE TRIGGER external_admission_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.phase='STARTED' BEGIN SELECT RAISE(ABORT,'controlled execution admission fault'); END;",
    );
    let end = chrono::Utc::now().timestamp_millis() + 1;
    let range = json!({"start_time":0,"end_time":end,"limit":5000,"dry_run":false});
    for (token, path, payload) in [
        (manager, execute_path.as_str(), Some(formal.clone())),
        (manager, check_path.as_str(), Some(saved_check.clone())),
        (manager, check_path.as_str(), Some(temporary.clone())),
        (manager, "/api/admin/fx-rates/refresh", None),
        (
            admin,
            "/api/admin/metrics/reconciliation/run",
            Some(range.clone()),
        ),
        (
            admin,
            "/api/admin/metrics/reconciliation/repair",
            Some(range.clone()),
        ),
        (
            admin,
            "/api/admin/cost-analysis/reconciliation/run",
            Some(json!({"start_time":0,"end_time":end,"limit":5000})),
        ),
        (admin, "/api/admin/cost-analysis/usd-backfill", None),
    ] {
        let (status, body) = send(router, request(Method::POST, path, Some(token), payload)).await;
        assert!(
            matches!(
                status,
                StatusCode::INTERNAL_SERVER_ERROR | StatusCode::SERVICE_UNAVAILABLE
            ),
            "{path}: {body}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(source_snapshot(url), source_before);
    assert_eq!(
        rows(
            url,
            "SELECT CAST(request_record_id AS TEXT) AS value FROM metric_ingested_request_record ORDER BY request_record_id"
        ),
        derived_before
    );
    assert!(external(url).is_empty());
    let attempts = provider::records(url)
        .into_iter()
        .filter(|(root, phases)| {
            root["summary"]["kind"] == "ATTEMPT"
                && phases == &["FAILED"]
                && matches!(
                    root["kind"].as_str(),
                    Some(
                        "DIAGNOSTIC_EXECUTE"
                            | "PROVIDER_CHECK"
                            | "FX_REFRESH"
                            | "STATISTICS_RECONCILE"
                            | "STATISTICS_REPAIR"
                            | "COST_RECONCILE"
                            | "COST_USD_BACKFILL"
                    )
                )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        attempts.len(),
        8,
        "available failure storage records each admission refusal once"
    );
    assert!(
        attempts
            .iter()
            .all(|(root, _)| root["target"]["kind"] == "UNRESOLVED")
    );
    execute(url, "DROP TRIGGER external_admission_fault;");
    for path in [
        "/api/admin/metrics/reconciliation/run",
        "/api/admin/cost-analysis/reconciliation/run",
    ] {
        assert_eq!(
            send(
                router,
                request(Method::POST, path, Some(manager), Some(range.clone()))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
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
    let formal_records = external(url);
    assert_eq!(formal_records.len(), 2);
    assert!(
        formal_records
            .iter()
            .all(|(_, phases)| phases == &["STARTED", "SUCCEEDED"])
    );
    for (root, _) in &formal_records {
        assert!(root["actor"]["identity"]["user_id"].as_i64().unwrap() != owner);
        let id = root["id"].as_i64().unwrap();
        let linked = rows(
            url,
            &format!(
                "SELECT request_id AS value FROM operation_audit_stage WHERE operation_id={id} AND sequence=1"
            ),
        );
        assert_eq!(linked.len(), 1);
        assert_eq!(
            rows(
                url,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE request_id='{}' AND user_id={owner}",
                    linked[0]
                )
            ),
            ["1"]
        );
    }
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
    let failed_id = external(url).last().unwrap().0["id"].as_i64().unwrap();
    assert_eq!(
        rows(
            url,
            &format!(
                "SELECT result AS value FROM operation_audit_stage WHERE operation_id={failed_id} AND sequence=1"
            )
        ),
        ["TRANSPORT_FAILED"]
    );
    reject.store(false, Ordering::SeqCst);
    assert_eq!(
        source_snapshot(url),
        source_after_formal,
        "temporary checks do not create request or financial evidence"
    );
    // A lost terminal append preserves STARTED, while the successful call is
    // returned once; no audit retry runs the business action again.
    execute(
        url,
        "CREATE TRIGGER external_result_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence>0 BEGIN SELECT RAISE(ABORT,'controlled terminal append failure'); END;",
    );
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
    assert_eq!(external(url).last().unwrap().1, ["STARTED"]);
    execute(url, "DROP TRIGGER external_result_fault;");
    blocking.store(true, Ordering::SeqCst);
    let req = request(Method::POST, &check_path, Some(manager), Some(temporary));
    let task_router = router.clone();
    let task = tokio::spawn(async move { task_router.oneshot(req).await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), reached.notified())
        .await
        .unwrap();
    let cancelled = external(url).last().unwrap().0["id"].clone();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    release.notify_one();
    terminal(url, &cancelled, "UNKNOWN").await;
    assert_eq!(source_snapshot(url), source_after_formal);
    let patch_path = format!("/api/admin/provider/{pid}/request-patches");
    let patch=call(router,manager,Method::POST,&patch_path,json!({"provider_id":pid,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/messages","operation":"SET","value_json":0}]})).await;
    let before_calls = calls.load(Ordering::SeqCst);
    let invalid=send(router,request(Method::POST,&check_path,Some(manager),Some(json!({"draft_model":{"upstream_model_name":"audit-execution-model"},"provider_credential":"private-temporary-credential"})))).await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST, "{}", invalid.1);
    assert_eq!(calls.load(Ordering::SeqCst), before_calls);
    let invalid_root = external(url).last().unwrap().0["id"].as_i64().unwrap();
    assert_eq!(
        rows(
            url,
            &format!(
                "SELECT result AS value FROM operation_audit_stage WHERE operation_id={invalid_root} AND sequence=1"
            )
        ),
        ["INVALID_INPUT"]
    );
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
    // All repair commands leave exact source and financial facts intact.
    let before_preview = provider::records(url).len();
    let preview = call(
        router,
        admin,
        Method::POST,
        "/api/admin/metrics/reconciliation/preview",
        range.clone(),
    )
    .await;
    assert_eq!(preview["summary"]["ingested"], 0);
    let mut dry = range.clone();
    dry["dry_run"] = json!(true);
    call(
        router,
        admin,
        Method::POST,
        "/api/admin/metrics/reconciliation/run",
        dry.clone(),
    )
    .await;
    call(
        router,
        admin,
        Method::POST,
        "/api/admin/metrics/reconciliation/repair",
        dry,
    )
    .await;
    assert_eq!(provider::records(url).len(), before_preview);
    call(
        router,
        admin,
        Method::POST,
        "/api/admin/metrics/reconciliation/run",
        range.clone(),
    )
    .await;
    let repaired = call(
        router,
        admin,
        Method::POST,
        "/api/admin/metrics/reconciliation/repair",
        range,
    )
    .await;
    assert!(
        repaired["deleted_ingest_markers"].as_u64().unwrap() > 0,
        "{repaired}"
    );
    assert!(
        repaired["reconciliation"]["ingested"].as_u64().unwrap() > 0,
        "{repaired}"
    );
    execute(
        url,
        "DELETE FROM cost_analysis_component_projection; DELETE FROM cost_analysis_request_projection;",
    );
    let cost = call(
        router,
        admin,
        Method::POST,
        "/api/admin/cost-analysis/reconciliation/run",
        json!({"start_time":0,"end_time":end,"limit":5000}),
    )
    .await;
    assert!(cost["counts"]["repaired"].as_u64().unwrap() > 0, "{cost}");
    assert_eq!(cost["counts"]["failed"], 0, "{cost}");
    let (usd_status, usd) = send(
        router,
        request(
            Method::POST,
            "/api/admin/cost-analysis/usd-backfill",
            Some(admin),
            None,
        ),
    )
    .await;
    // The normal writer has already projected every new CostFact. Historical
    // missing projections are covered by the actual backfill owner test.
    assert_eq!(usd_status, StatusCode::BAD_REQUEST, "{usd}");
    assert_eq!(usd["code"], 1001, "{usd}");
    assert_eq!(usd["msg"], "USD backfill has no work", "{usd}");
    let persisted_usd = call(
        router,
        admin,
        Method::GET,
        "/api/admin/cost-analysis/usd-backfill",
        Value::Null,
    )
    .await;
    assert_eq!(persisted_usd, Value::Null);
    let (usd_root, usd_phases) = external(url)
        .into_iter()
        .rev()
        .find(|(root, _)| root["kind"] == "COST_USD_BACKFILL")
        .unwrap();
    assert_eq!(usd_phases, ["STARTED", "FAILED"]);
    assert_eq!(
        rows(
            url,
            &format!(
                "SELECT result AS value FROM operation_audit_stage WHERE operation_id={} AND sequence=1",
                usd_root["id"].as_i64().unwrap()
            )
        ),
        ["NOT_FOUND"]
    );
    call(
        router,
        manager,
        Method::POST,
        "/api/admin/fx-rates/refresh",
        Value::Null,
    )
    .await;
    assert_eq!(source_snapshot(url), source_after_formal);
    for kind in [
        "STATISTICS_RECONCILE",
        "STATISTICS_REPAIR",
        "COST_RECONCILE",
        "FX_REFRESH",
    ] {
        let (_, phases) = external(url)
            .into_iter()
            .rev()
            .find(|(root, _)| root["kind"] == kind)
            .unwrap();
        assert_eq!(phases, ["STARTED", "SUCCEEDED"], "{kind}");
    }
    for (root, phases) in external(url) {
        let safe = root.to_string();
        assert!(
            !safe.contains("private-")
                && !safe.contains(&address.to_string())
                && !safe.contains("DIAGNOSTIC_OK")
        );
        assert_eq!(root["summary"], json!({"kind":"EXECUTION"}));
        assert!(
            phases == ["STARTED"]
                || phases == ["STARTED", "SUCCEEDED"]
                || phases == ["STARTED", "FAILED"]
                || phases == ["STARTED", "UNKNOWN"]
        );
    }
    state.take_operation_actors_for_test();
    upstream_task.abort();
    let _ = upstream_task.await;
    let _ = database;
}
