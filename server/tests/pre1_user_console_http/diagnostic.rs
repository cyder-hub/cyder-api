use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance,
    user::{CreateUserKeyInput, UserKeyRepository},
};
use diesel::{RunQueryDsl, sql_types::BigInt};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn verify(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    admin: &str,
    manager: &str,
    other_manager: &str,
    user: &str,
    user_id: i64,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let upstream = Router::new().fallback(move |uri: axum::http::Uri, headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
        let observed = observed.clone();
        async move {
            assert_eq!(uri.path(), "/v1/chat/completions");
            assert_eq!(headers[header::AUTHORIZATION], "Bearer synthetic-diagnostic-upstream");
            assert_eq!(body["model"], "diagnostic-upstream-model");
            observed.fetch_add(1, Ordering::SeqCst);
            axum::Json(json!({"id":"pre1-manager-diagnostic","object":"chat.completion","created":1,"model":"diagnostic-upstream-model","choices":[{"index":0,"message":{"role":"assistant","content":"DIAGNOSTIC_OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}}))
        }
    });
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, upstream).await.unwrap();
    });
    let (status, provider, _) = send(router, request(Method::POST, "/api/admin/provider", Some(manager), Some(json!({
        "name":"Manager diagnostic", "provider_key":"manager-diagnostic", "channel_type":"OPENAI_COMPATIBLE",
        "channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}
    })))).await;
    assert_eq!(status, StatusCode::OK, "{provider}");
    let provider_id = provider["data"]["id"].as_i64().unwrap();
    let (status, credential, _) = send(
        router,
        request(
            Method::POST,
            &format!("/api/admin/provider/{provider_id}/credentials"),
            Some(manager),
            Some(json!({"api_key":"synthetic-diagnostic-upstream","description":null})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{credential}");
    let (status, model, _) = send(router, request(Method::POST, "/api/admin/model", Some(manager), Some(json!({
        "provider_id":provider_id,"public_name":"manager-diagnostic","upstream_model_name":"diagnostic-upstream-model","capabilities":["CONVERSATION"],
        "billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]
    })))).await;
    assert_eq!(status, StatusCode::OK, "{model}");
    let model_id = model["data"]["id"].as_i64().unwrap();
    let key_id = database.id_generator().generate_id();
    let key = UserKeyRepository::issue(
        database,
        CreateUserKeyInput {
            user_id,
            name: "admin-selected diagnostic consumer".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: chrono::Utc::now().timestamp_millis(),
        },
        &ApiKeyIssuance::new(key_id, "synthetic-diagnostic-downstream", None),
    )
    .await
    .unwrap();
    let (status, settings, _) = send(
        router,
        request(
            Method::PUT,
            "/api/admin/model-diagnostics/settings",
            Some(admin),
            Some(json!({"expected_revision":0,"default_api_key_id":key.id})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (status, settings, _) = send(
        router,
        request(
            Method::GET,
            "/api/admin/model-diagnostics/settings",
            Some(manager),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(settings["data"]["default_api_key_id"], key.id);
    assert_eq!(settings["data"]["availability"], "AVAILABLE");
    let plan_path = format!("/api/admin/provider/{provider_id}/diagnostics/plan");
    let selection = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":model_id});
    let (status, preview, _) = send(
        router,
        request(
            Method::POST,
            &plan_path,
            Some(manager),
            Some(selection.clone()),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["data"]["consumer"]["api_key_id"], key.id);
    let mut prepare = selection;
    prepare["intent"] = json!("PREPARE");
    prepare["preview_fingerprint"] = preview["data"]["fingerprint"].clone();
    let (status, prepared, _) = send(
        router,
        request(Method::POST, &plan_path, Some(manager), Some(prepare)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "planning never dispatches");
    let item = prepared["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["case_id"] == "CONVERSATION_TEXT_NON_STREAMING")
        .unwrap();
    let command = json!({"execution_credential":item["execution_credential"]});
    let execute = format!("/api/admin/provider/{provider_id}/diagnostics/execute");
    let before = business_snapshot(db);
    #[derive(diesel::QueryableByName)]
    struct AuditId {
        #[diesel(sql_type = BigInt)]
        value: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let last_audit = diesel::sql_query("SELECT COALESCE(MAX(id),0) AS value FROM operation_audit")
        .get_result::<AuditId>(&mut connection)
        .unwrap()
        .value;
    drop(connection);
    for actor in [user, other_manager, admin] {
        let (status, denied, _) = send(
            router,
            request(Method::POST, &execute, Some(actor), Some(command.clone())),
        )
        .await;
        assert!(
            !status.is_success(),
            "foreign actor consumed credential: {denied}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let without_audit = |rows: Vec<String>| {
        rows.into_iter()
            .filter(|r| {
                !r.starts_with("operation_audit:") && !r.starts_with("operation_audit_stage:")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        without_audit(business_snapshot(db)),
        without_audit(before),
        "foreign credentials cannot change source/business facts or dispatch"
    );
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let failures = diesel::sql_query("SELECT COUNT(*) AS value FROM operation_audit WHERE id>$1")
        .bind::<BigInt, _>(last_audit)
        .get_result::<AuditId>(&mut connection)
        .unwrap();
    assert_eq!(
        failures.value, 0,
        "diagnostic validation and execution create no operation records"
    );
    drop(connection);
    let (status, executed, _) = send(
        router,
        request(Method::POST, &execute, Some(manager), Some(command)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{executed}");
    assert_eq!(
        executed["data"]["result"]["status"], "SUCCEEDED",
        "{executed}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    state.flush_request_records().await;
    let ids = executed["data"]["result"]["request_ids"]
        .as_array()
        .unwrap();
    assert_eq!(ids.len(), 1);
    let request_id = ids[0].as_str().unwrap();
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let mut conn = diesel::SqliteConnection::establish(db).unwrap();
    let persisted = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r WHERE r.request_id=$1 AND r.user_id=$2 AND r.api_key_id=$3 AND r.request_source='ADMIN_DIAGNOSTIC' ")
        .bind::<diesel::sql_types::Text,_>(request_id).bind::<BigInt,_>(user_id).bind::<BigInt,_>(key.id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        persisted.value, 1,
        "the selected consumer owns native Evidence V24"
    );
    let records = diesel::sql_query("SELECT COUNT(*) AS value FROM operation_audit WHERE id>$1")
        .bind::<BigInt, _>(last_audit)
        .get_result::<AuditId>(&mut conn)
        .unwrap();
    assert_eq!(
        records.value, 0,
        "the real diagnostic dispatch creates no operation record"
    );
    let retired = diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name IN ('diagnostic_settings','request_diagnostic_context','request_transform_segment_projection','request_transform_issue_projection','operation_audit_stage')")
        .get_result::<Count>(&mut conn).unwrap();
    assert_eq!(retired.value, 0);

    let usage=diesel::sql_query("SELECT COUNT(*) AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1 AND d.record_format_version=24 AND d.primary_usage_flags<>0")
        .bind::<diesel::sql_types::Text,_>(request_id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        usage.value, 1,
        "production dispatch commits immutable native usage"
    );
    let money=diesel::sql_query("SELECT COUNT(*) AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1 AND d.primary_cost_status='UNRATED' AND d.primary_pricing_status='UNRATED' AND d.primary_amount_picos=0 AND d.primary_usd_amount_picos=0 AND d.primary_wallet_amount_picos=0 AND (d.pricing_flags & 1)<>0")
        .bind::<diesel::sql_types::Text,_>(request_id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        money.value, 1,
        "unbound prices preserve unpriced flags and zero saved amounts in the same atomic terminal commit"
    );
    for tail in [
        "",
        "/diagnostics",
        "/artifacts",
        "/artifacts/upstream-request/content",
    ] {
        let path = format!("/api/admin/request-records/{request_id}{tail}");
        let (status, body, no_store) =
            send(router, request(Method::GET, &path, Some(manager), None)).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "manager operational artifact read {path}"
        );
        assert!(no_store);
        if tail == "/diagnostics" {
            let facts = &body["data"];
            assert_eq!(facts["record_format_version"], 24);
            assert_eq!(facts["request_source"], "ADMIN_DIAGNOSTIC");
            assert!(facts.get("billing").is_none());
            assert!(facts.get("sensitive_content").is_some());
            for key in ["request_transform_status", "response_transform_status"] {
                assert!(
                    [
                        "NOT_EXECUTED",
                        "PASSTHROUGH",
                        "CONVERTED",
                        "LOSSY",
                        "REJECTED",
                        "ERROR",
                        "UNKNOWN"
                    ]
                    .contains(&facts[key].as_str().unwrap())
                );
            }
            for side in ["request", "response"] {
                assert!(facts["transform"][side]["availability"].is_string());
                assert!(facts["transform"][side]["events"].is_array());
            }
        }
        if tail.ends_with("/content") {
            assert_eq!(body["model"], "diagnostic-upstream-model");
            assert!(body["messages"].is_array());
        }
        assert_eq!(
            send(router, request(Method::GET, &path, Some(user), None))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    upstream_task.abort();
}
