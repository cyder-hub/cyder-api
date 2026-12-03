use super::*;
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
    let (status, me, _) = send(router, request(Method::GET, "/api/me", Some(manager), None)).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    let manager_id = me["data"]["user_id"].as_i64().unwrap();
    let (_, keys, _) = send(
        router,
        request(Method::GET, "/api/me/keys", Some(manager), None),
    )
    .await;
    assert!(keys["data"]["items"].as_array().unwrap().is_empty());
    let actor_before = cyder_database::user::UserRepository::get(database, manager_id)
        .await
        .unwrap()
        .wallet;
    let user_before = cyder_database::user::UserRepository::get(database, user_id)
        .await
        .unwrap()
        .wallet;
    assert_eq!(actor_before.amounts().available(), 0);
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
    assert!(preview["data"].get("consumer").is_none());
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
    let result = &executed["data"]["result"];
    assert_eq!(result["billing_confirmed"], true);
    assert_eq!(result["known_costs"], json!([]));
    assert_eq!(result["cost_status"], "NOT_BILLABLE");
    assert_eq!(result["cost_exemptions"], json!(["NO_EFFECTIVE_RATE_CARD"]));
    assert_eq!(result["unknown_cost_request_count"], 0);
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
    let persisted = diesel::sql_query("SELECT COUNT(*) AS value FROM request_record r WHERE r.request_id=$1 AND r.user_id=$2 AND r.api_key_id IS NULL AND r.api_key_credential_id IS NULL AND r.request_source='ADMIN_DIAGNOSTIC' ")
        .bind::<diesel::sql_types::Text,_>(request_id).bind::<BigInt,_>(manager_id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        persisted.value, 1,
        "the signed session actor owns keyless native Evidence"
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

    let usage=diesel::sql_query("SELECT COUNT(*) AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1 AND d.primary_usage_flags<>0")
        .bind::<diesel::sql_types::Text,_>(request_id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        usage.value, 1,
        "production dispatch commits immutable native usage"
    );
    let money=diesel::sql_query("SELECT COUNT(*) AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1 AND d.primary_cost_status='NOT_BILLABLE' AND d.primary_pricing_status='NOT_BILLABLE' AND d.primary_amount_picos=0 AND d.primary_usd_amount_picos=0 AND d.primary_wallet_amount_picos=0 AND d.pricing_flags=0 AND NOT EXISTS (SELECT 1 FROM credit_transaction t WHERE t.request_record_id=r.record_id)")
        .bind::<diesel::sql_types::Text,_>(request_id).get_result::<Count>(&mut conn).unwrap();
    assert_eq!(
        money.value, 1,
        "unbound formal diagnostics retain native facts without monetary participation"
    );
    assert_eq!(
        cyder_database::user::UserRepository::get(database, manager_id)
            .await
            .unwrap()
            .wallet,
        actor_before
    );
    assert_eq!(
        cyder_database::user::UserRepository::get(database, user_id)
            .await
            .unwrap()
            .wallet,
        user_before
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
        if tail.is_empty() {
            assert_eq!(
                body["data"]["diagnostic_cost_exemptions"],
                json!([{"tool_ordinal":null,"reason":"NO_EFFECTIVE_RATE_CARD"}])
            );
        }
        if tail == "/diagnostics" {
            let facts = &body["data"];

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
    let personal_path = format!("/api/me/request-records/{request_id}");
    for caller in [manager, user] {
        assert_eq!(
            send(
                router,
                request(Method::GET, &personal_path, Some(caller), None)
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    let (status, issued, _) = send(
        router,
        request(
            Method::POST,
            "/api/me/keys",
            Some(user),
            Some(json!({"name":"ordinary statistics sample"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ordinary_secret = issued["data"]["api_key"].as_str().unwrap();
    let (status, ordinary, _) = send(
        router,
        request(
            Method::POST,
            "/ai/openai/chat/completions",
            Some(ordinary_secret),
            Some(json!({"model":"manager-diagnostic/manager-diagnostic","messages":[{"role":"user","content":"ordinary sample"}]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ordinary}");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    state.flush_request_records().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}
