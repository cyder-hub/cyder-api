use crate::native_http::{application, request, send};
use axum::{
    Router,
    http::{Method, StatusCode},
};
use serde_json::{Value, json};

#[test]
fn direct_patch_crud_roles_reactivation_and_inheritance_use_management_http() {
    crate::native_http::run_child("patch::patch_child");
}

pub(super) async fn command(
    router: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> Value {
    let (status, response, _) = send(router, request(method, path, Some(token), body)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {response}");
    response["data"].clone()
}

async fn approval(router: &Router, admin: &str, scope: &str) -> Value {
    command(
        router,
        Method::POST,
        "/api/auth/reauth",
        admin,
        Some(json!({"scope":scope,"method":"password","password":crate::native_http::password()})),
    )
    .await["approval_ticket"]
        .clone()
}

pub(super) async fn account(router: &Router, admin: &str, name: &str, manager: bool) -> String {
    let ticket = approval(router, admin, "user_create").await;
    let created = command(router, Method::POST, "/api/admin/user/", admin,
        Some(json!({"username":name,"nickname":name,"opening_balance_micros":0,"approval_ticket":ticket}))).await;
    if manager {
        let ticket = approval(router, admin, "user_role_change").await;
        command(router, Method::POST, &format!("/api/admin/user/{}/role", created["user"]["id"].as_i64().unwrap()), admin,
            Some(json!({"role":"manager","expected_revision":created["user"]["revision"],
            "expected_credential_revision":created["user"]["credential_revision"],"approval_ticket":ticket}))).await;
    }
    let (status, login, _) = send(
        router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":name,"password":created["password"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    login["data"]["access_token"].as_str().unwrap().to_owned()
}

fn input(
    provider: i64,
    model: Option<i64>,
    suffix: Option<&str>,
    enabled: bool,
    rules: Value,
) -> Value {
    json!({"provider_id":provider,"model_id":model,"request_contract":"CHAT_COMPLETIONS",
        "suffix":suffix,"enabled":enabled,"expose_in_models":false,"rules":rules})
}
fn rules(value: f64) -> Value {
    json!([{"placement":"BODY","target":"/temperature","operation":"SET","value_json":value}])
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn patch_child() {
    let (_database, _state, router) = application().await;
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
    let manager = account(&router, admin, "patch_manager", true).await;
    let user = account(&router, admin, "patch_user", false).await;
    let provider = command(&router, Method::POST, "/api/admin/provider", &manager,
        Some(json!({"name":"Patch HTTP","provider_key":"patch-http","channel_type":"OPENAI_COMPATIBLE",
        "channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":"https://patch.invalid/v1",
            "use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}}))).await;
    let provider_id = provider["id"].as_i64().unwrap();
    let model = command(&router, Method::POST, "/api/admin/model", &manager,
        Some(json!({"provider_id":provider_id,"public_name":"patch-http-model","upstream_model_name":"patch-upstream",
            "capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]}))).await;
    let model_id = model["id"].as_i64().unwrap();
    let provider_root = format!("/api/admin/provider/{provider_id}/request-patches");
    let model_root = format!("/api/admin/provider/{provider_id}/models/{model_id}/request-patches");
    for root in [&provider_root, &model_root] {
        for (method, path, body) in [
            (Method::GET, root.to_string(), None),
            (
                Method::POST,
                root.to_string(),
                Some(input(provider_id, None, None, true, rules(0.7))),
            ),
            (
                Method::PUT,
                format!("{root}/1"),
                Some(input(provider_id, None, None, true, rules(0.7))),
            ),
            (Method::DELETE, format!("{root}/1"), None),
            (
                Method::GET,
                format!("{root}/explain?request_contract=CHAT_COMPLETIONS"),
                None,
            ),
        ] {
            let (status, _, _) = send(&router, request(method, &path, Some(&user), body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        }
        for retired in ["preview", "apply"] {
            let (status, _, _) = send(
                &router,
                request(
                    Method::POST,
                    &format!("{root}/{retired}"),
                    Some(&manager),
                    Some(json!({})),
                ),
            )
            .await;
            assert!(!status.is_success());
        }
    }
    let mut provider_input = input(provider_id, None, Some("careful"), true, rules(0.7));
    provider_input["expose_in_models"] = json!(true);
    let suffix = command(
        &router,
        Method::POST,
        &provider_root,
        &manager,
        Some(provider_input.clone()),
    )
    .await;
    assert!(suffix["rules"][0]["value_json"].is_string());
    assert!(suffix["rules"][0].get("created_at").is_none());
    assert!(suffix["rules"][0].get("updated_at").is_none());
    let (status, conflict, _) = send(
        &router,
        request(
            Method::POST,
            &provider_root,
            Some(admin),
            Some(provider_input),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{conflict}");
    for public_name in ["patch-logical", "patch-logical-clash"] {
        command(
            &router,
            Method::POST,
            "/api/admin/logical_model",
            &manager,
            Some(json!({"public_name":public_name,"target_model_id":model_id,
            "capability_policy":{"mode":"FOLLOW_TARGET"}})),
        )
        .await;
    }
    let (status, conflict, _) = send(
        &router,
        request(
            Method::POST,
            &provider_root,
            Some(&manager),
            Some(input(provider_id, None, Some("clash"), true, rules(0.3))),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["code"], 1210);
    let explain_path =
        format!("{model_root}/explain?request_contract=CHAT_COMPLETIONS&suffix=careful");
    let empty = input(
        provider_id,
        Some(model_id),
        Some("careful"),
        true,
        json!([]),
    );
    let child = command(&router, Method::POST, &model_root, &manager, Some(empty)).await;
    let child_id = child["variant"]["id"].as_i64().unwrap();
    let child_path = format!("{model_root}/{child_id}");
    let inherited = command(&router, Method::GET, &explain_path, &manager, None).await;
    assert_eq!(inherited["evaluation"]["executable"], true);
    assert_eq!(inherited["evaluation"]["exposed_in_models"], false);
    assert!(inherited.get("historical_snapshot").is_none());
    for entry in inherited["evaluation"]["explain"].as_array().unwrap() {
        assert!(entry["rule"].get("created_at").is_none());
        assert!(entry["rule"].get("updated_at").is_none());
    }
    let own = input(
        provider_id,
        Some(model_id),
        Some("careful"),
        true,
        rules(0.5),
    );
    let replaced = command(
        &router,
        Method::PUT,
        &child_path,
        &manager,
        Some(own.clone()),
    )
    .await;
    let mut disabled = own.clone();
    disabled["enabled"] = json!(false);
    command(&router, Method::PUT, &child_path, admin, Some(disabled)).await;
    let masked = command(&router, Method::GET, &explain_path, &manager, None).await;
    assert_eq!(masked["evaluation"]["executable"], false);
    let enabled = command(
        &router,
        Method::PUT,
        &child_path,
        &manager,
        Some(own.clone()),
    )
    .await;
    assert_eq!(enabled["variant"]["id"], replaced["variant"]["id"]);
    assert_eq!(
        enabled["rules"][0]["value_json"],
        replaced["rules"][0]["value_json"]
    );
    assert_eq!(enabled["variant"]["expose_in_models"], false);
    let noop = command(&router, Method::PUT, &child_path, &manager, Some(own)).await;
    assert_eq!(
        noop["variant"]["current_version_id"],
        enabled["variant"]["current_version_id"]
    );
    let active = command(&router, Method::GET, &explain_path, &manager, None).await;
    assert_eq!(active["evaluation"]["executable"], true);
    assert_eq!(active["evaluation"]["exposed_in_models"], false);
    command(&router, Method::DELETE, &child_path, &manager, None).await;
    let inherited = command(&router, Method::GET, &explain_path, &manager, None).await;
    assert_eq!(inherited["evaluation"]["executable"], true);
    assert_eq!(inherited["evaluation"]["exposed_in_models"], true);
    assert_eq!(
        inherited["evaluation"]["effective_rules"][0]["source_version_id"],
        suffix["variant"]["current_version_id"]
    );
    let base = command(
        &router,
        Method::POST,
        &provider_root,
        &manager,
        Some(input(provider_id, None, None, true, rules(0.9))),
    )
    .await;
    let base_path = format!(
        "{provider_root}/{}",
        base["variant"]["id"].as_i64().unwrap()
    );
    for enabled in [true, false] {
        for (method, path) in [(Method::POST, &model_root), (Method::PUT, &base_path)] {
            let owner = if method == Method::POST {
                Some(model_id)
            } else {
                None
            };
            let (status, _, _) = send(
                &router,
                request(
                    method,
                    path,
                    Some(&manager),
                    Some(input(provider_id, owner, None, enabled, json!([]))),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
    }
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            &provider_root,
            Some(&manager),
            Some(input(
                provider_id + 1,
                None,
                Some("wrong-owner"),
                true,
                rules(0.4),
            )),
        ),
    )
    .await;
    assert!(status.is_client_error());
    for query in [
        "request_contract=OPENAI_EMBEDDINGS",
        "request_contract=XAI_IMAGES_EDITS",
        "request_contract=CHAT_COMPLETIONS&historical_snapshot=true",
    ] {
        let (status, _, _) = send(
            &router,
            request(
                Method::GET,
                &format!("{provider_root}/explain?{query}"),
                Some(&manager),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    command(&router, Method::DELETE, &base_path, &manager, None).await;
    command(
        &router,
        Method::GET,
        "/api/admin/logical_model/public-name-registry",
        &manager,
        None,
    )
    .await;
}
