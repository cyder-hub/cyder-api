//! Logical-only visibility and stable Provider exclusions through real Manager
//! writes and proxy requests. This fixture restores its policy and grants.
use super::*;

async fn replace_group(router: &Router, admin: &str, id: i64, rules: Value, enabled: bool) {
    let path = format!("/api/admin/user-groups/{id}");
    let (status, group, _) =
        send(router, request(Method::GET, &path, Some(admin), None, None)).await;
    assert_eq!(status, StatusCode::OK, "{group}");
    manager(
        router,
        Method::PUT,
        &path,
        admin,
        json!({
            "expected_revision":group["data"]["state"]["revision"],
            "name":"V6 allowed", "default_action":"DENY", "is_enabled":enabled, "rules":rules,
        }),
    )
    .await;
}

async fn view(router: &Router, access: &str) -> Value {
    let (status, value, _) = send(
        router,
        request(
            Method::GET,
            "/api/me/sensitive-content",
            Some(access),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value["data"].clone()
}

pub(super) async fn verify(
    router: &Router,
    state: &AppState,
    db: &str,
    capture: &Upstream,
    admin: &str,
    access: &str,
    group: i64,
    revision: &mut i64,
) {
    let logical = manager(
        router,
        Method::POST,
        "/api/admin/logical_model",
        admin,
        json!({
            "public_name":"guard-logical-only", "target_model_id":110, "is_enabled":true,
            "capability_policy":{"mode":"FOLLOW_TARGET"},
        }),
    )
    .await;
    let id = logical["id"].as_i64().unwrap();
    let rules =
        json!([{"effect":"ALLOW", "target":{"target_kind":"LOGICAL_MODEL","target_id":id}}]);
    replace_group(router, admin, group, rules.clone(), true).await;
    let visible = view(router, access).await;
    assert_eq!(visible["providers"].as_array().unwrap().len(), 1);
    assert_eq!(visible["providers"][0]["id"], 100);
    let (status, models, _) = send(
        router,
        request(Method::GET, "/api/me/models", Some(access), None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(
        models["data"]["items"][0]["logical_names"],
        json!(["guard-logical-only"])
    );
    assert!(
        models["data"]["items"][0]["direct_names"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let mut excluded = policy(vec![exact(
        "logical-exclusion-secret",
        "ACCESS_TARGET",
        RuleAction::Block,
    )]);
    excluded.excluded_provider_ids = vec![100];
    save_policy(router, access, revision, excluded.clone()).await;
    let before = capture.requests.lock().unwrap().len();
    let (status, response, _) = send(
        router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(
                "guard-logical-only",
                "logical-exclusion-secret",
            )),
            Some("logical-only-excluded"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(capture.requests.lock().unwrap().len(), before + 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&capture.requests.lock().unwrap().last().unwrap().1)
            .unwrap()["messages"][0]["content"],
        "logical-exclusion-secret"
    );
    let (status, _, _) = send(
        router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(MODEL, "direct denied")),
            Some("logical-only-direct-denied"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(capture.requests.lock().unwrap().len(), before + 1);

    manager(
        router,
        Method::PUT,
        &format!("/api/admin/logical_model/{id}"),
        admin,
        json!({
            "expected_revision":logical["revision"], "public_name":"guard-logical-only",
            "target_model_id":210, "is_enabled":true, "capability_policy":{"mode":"FOLLOW_TARGET"},
        }),
    )
    .await;
    let rebound = view(router, access).await;
    assert_eq!(rebound["providers"].as_array().unwrap().len(), 1);
    assert_eq!(rebound["providers"][0]["id"], 200);
    assert_eq!(rebound["policy"]["excluded_provider_ids"], json!([100]));
    assert_pre_dispatch(
        router,
        state,
        db,
        capture,
        "logical-rebound-not-excluded",
        conversation("guard-logical-only", "logical-exclusion-secret"),
        "SENSITIVE_CONTENT_BLOCKED",
    )
    .await;

    // Revocation must preserve old invisible exclusions and still allow removal.
    replace_group(router, admin, group, json!([]), true).await;
    let revoked = view(router, access).await;
    assert_eq!(revoked["providers"], json!([]));
    assert_eq!(revoked["policy"]["excluded_provider_ids"], json!([100]));
    excluded.excluded_provider_ids.clear();
    save_policy(router, access, revision, excluded).await;
    assert_eq!(
        view(router, access).await["policy"]["excluded_provider_ids"],
        json!([])
    );
    replace_group(router, admin, group, rules, false).await;
    assert_eq!(view(router, access).await["providers"], json!([]));
    // Restore the original default grant and disabled policy for the rest of V9.
    let path = format!("/api/admin/user-groups/{group}");
    let (_, current, _) = send(router, request(Method::GET, &path, Some(admin), None, None)).await;
    manager(
        router,
        Method::PUT,
        &path,
        admin,
        json!({"expected_revision":current["data"]["state"]["revision"],
        "name":"V6 allowed", "default_action":"ALLOW", "is_enabled":true, "rules":[]}),
    )
    .await;
    save_policy(router, access, revision, PolicyDraft::default()).await;
}
