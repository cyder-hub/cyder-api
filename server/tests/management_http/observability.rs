use crate::{
    native_http::{application, request, send},
    patch::{account, command},
};
use axum::{
    body::to_bytes,
    http::{Method, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Read, time::Duration};
use tower::ServiceExt;

#[test]
fn diagnostics_and_performance_keep_native_contracts_and_fixed_roles() {
    crate::native_http::run_child("observability::observability_child");
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn observability_child() {
    let (_database, state, router) = application().await;
    state.disable_unstarted_workers_for_test();
    let (status, boot, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let admin = boot["data"]["access_token"].as_str().unwrap();
    let manager = account(&router, admin, "observation_manager", true).await;
    let user = account(&router, admin, "observation_user", false).await;
    for token in [&manager, &user] {
        for (method, path, body) in [
            (Method::GET, "/api/admin/performance-logs/status", None),
            (
                Method::POST,
                "/api/admin/performance-logs/export",
                Some(json!({"from_ms":0,"to_ms":1})),
            ),
        ] {
            let (status, _, _) = send(&router, request(method, path, Some(token), body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
    }
    for token in [admin, &manager] {
        let overview = command(
            &router,
            Method::GET,
            "/api/admin/system/overview",
            token,
            None,
        )
        .await;
        let tasks = overview["task_supervision"]["tasks"].as_array().unwrap();
        assert_eq!(overview["task_supervision"]["summary"]["total"], 8);
        assert_eq!(
            tasks
                .iter()
                .map(|task| task["task_id"].as_str().unwrap())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                "request_evidence_persistence",
                "request_artifact_writer",
                "request_artifact_reconciler",
                "catalog_memory_cache_cleanup",
                "fx_rate_refresh",
                "credit_replenishment",
                "manager_session_cleanup",
                "performance_log_writer"
            ])
        );
    }
    let settings_path = "/api/admin/model-diagnostics/settings";
    let settings = command(&router, Method::GET, settings_path, &manager, None).await;
    let (status, _, _) = send(
        &router,
        request(
            Method::PUT,
            settings_path,
            Some(&manager),
            Some(json!({"expected_revision":settings["revision"],"default_api_key_id":null})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let key = command(
        &router,
        Method::POST,
        "/api/me/keys",
        admin,
        Some(json!({"name":"Diagnostic consumer"})),
    )
    .await;
    let selected = command(
        &router,
        Method::PUT,
        settings_path,
        admin,
        Some(
            json!({"expected_revision":settings["revision"],"default_api_key_id":key["key"]["id"]}),
        ),
    )
    .await;
    let provider = command(&router, Method::POST, "/api/admin/provider", &manager, Some(json!({"name":"Diagnostic observation","provider_key":"diagnostic-observation","channel_type":"OPENAI_COMPATIBLE","channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":"http://127.0.0.1:9/v1","use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}}))).await;
    let provider_id = provider["id"].as_i64().unwrap();
    command(
        &router,
        Method::POST,
        &format!("/api/admin/provider/{provider_id}/credentials"),
        &manager,
        Some(json!({"api_key":"synthetic-diagnostic-secret","description":"Synthetic only"})),
    )
    .await;
    let model = command(&router, Method::POST, "/api/admin/model", &manager, Some(json!({"provider_id":provider_id,"public_name":"diagnostic-model","upstream_model_name":"diagnostic-model","capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]}))).await;
    let plan_path = format!("/api/admin/provider/{provider_id}/diagnostics/plan");
    let execute_path = format!("/api/admin/provider/{provider_id}/diagnostics/execute");
    let mut input = json!({"intent":"PREVIEW","entry_kind":"MODEL_QUICK","model_id":model["id"]});
    let preview = command(
        &router,
        Method::POST,
        &plan_path,
        &manager,
        Some(input.clone()),
    )
    .await;
    assert!(preview["items"][0].get("execution_credential").is_none());
    input["intent"] = json!("PREPARE");
    input["preview_fingerprint"] = preview["fingerprint"].clone();
    let prepared = command(&router, Method::POST, &plan_path, &manager, Some(input)).await;
    let credential = prepared["items"][0]["execution_credential"]
        .as_str()
        .unwrap();
    let payload: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(credential.split_once('.').unwrap().0)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(payload.as_object().unwrap().len(), 16);

    assert_eq!(
        payload["expires_at"].as_i64().unwrap() - payload["issued_at"].as_i64().unwrap(),
        900
    );
    assert_eq!(payload["consumer_api_key_id"], key["key"]["id"]);
    assert_eq!(payload["model_version_id"], model["version_id"]);
    // All failures precede upstream execution.
    for (token, path, signed) in [
        (admin, execute_path.as_str(), credential),
        (&manager, execute_path.as_str(), "invalid.signature"),
        (
            &manager,
            "/api/admin/provider/1/diagnostics/execute",
            credential,
        ),
    ] {
        let (status, body, _) = send(
            &router,
            request(
                Method::POST,
                path,
                Some(token),
                Some(json!({"execution_credential":signed})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], 1226);
    }
    let second = command(
        &router,
        Method::POST,
        "/api/me/keys",
        admin,
        Some(json!({"name":"Changed diagnostic consumer"})),
    )
    .await;
    command(&router, Method::PUT, settings_path, admin, Some(json!({"expected_revision":selected["revision"],"default_api_key_id":second["key"]["id"]}))).await;
    let (status, body, _) = send(
        &router,
        request(
            Method::POST,
            &execute_path,
            Some(&manager),
            Some(json!({"execution_credential":credential})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], 1225);

    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = command(
                &router,
                Method::GET,
                "/api/admin/performance-logs/status",
                admin,
                None,
            )
            .await;
            if status["collector"]["flushed"].as_u64().unwrap() > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/admin/performance-logs/export",
            Some(admin),
            Some(json!({"from_ms":0,"to_ms":i64::MAX})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/gzip");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let compressed = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(compressed.as_ref())
        .read_to_string(&mut text)
        .unwrap();
    let rows: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.first().unwrap()["kind"], "EXPORT_BEGIN");
    assert_eq!(rows.last().unwrap()["kind"], "EXPORT_COMPLETE");
    assert!(rows.iter().any(|row| row["kind"] == "EXPORT_BOOT"));
    assert!(rows.iter().any(|row| row["kind"] == "BOOT"));
    for row in rows {
        if !row["kind"].as_str().unwrap().starts_with("EXPORT_") {
            assert_eq!(row.as_object().unwrap().len(), 34);
        }
    }
    assert!(!text.contains("synthetic-diagnostic-secret"));
}
