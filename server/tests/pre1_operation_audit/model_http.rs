use super::*;
use diesel::{Connection, RunQueryDsl};

fn records(url: &str) -> Vec<(Value, Vec<String>)> {
    provider::records(url)
        .into_iter()
        .filter(|(root, phases)| {
            phases
                .first()
                .is_some_and(|phase| phase == "COMMITTED" || phase == "STARTED")
                && root["kind"].as_str().is_some_and(|kind| {
                    kind.starts_with("MODEL_")
                        || kind.starts_with("LOGICAL_MODEL_")
                        || kind.starts_with("REQUEST_PATCH_")
                })
        })
        .collect()
}

fn model(provider_id: i64, name: &str) -> Value {
    json!({"provider_id":provider_id,"public_name":name,"upstream_model_name":name,
        "is_enabled":true,"direct_access_enabled":true,"capabilities":["CONVERSATION"],
        "default_image_tool_model_id":null,"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]})
}

async fn call(router: &Router, manager: &str, method: Method, path: &str, payload: Value) -> Value {
    let (status, body) = send(router, request(method, path, Some(manager), Some(payload))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}

pub(super) async fn contract(
    router: &Router,
    state: &Arc<AppState>,
    database: &Arc<DatabaseRuntime>,
    url: &str,
    manager_id: i64,
    manager: &str,
    user: &str,
) {
    let provider_id = call(
        router,
        manager,
        Method::POST,
        "/api/admin/provider",
        provider::create("audit-model-provider"),
    )
    .await["id"]
        .as_i64()
        .unwrap();
    assert!(records(url).is_empty());
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/model",
                Some(user),
                Some(model(provider_id, "private-denied"))
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let mut forged = model(provider_id, "private-forged");
    forged["actor"] = json!({"user_id":manager_id,"role":"admin"});
    assert_eq!(
        send(
            router,
            request(
                Method::POST,
                "/api/admin/model",
                Some(manager),
                Some(forged)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut conn = diesel::SqliteConnection::establish(url).unwrap();
    diesel::sql_query("CREATE TRIGGER operation_model_http_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'controlled model audit failure'); END").execute(&mut conn).unwrap();
    let (status, _) = send(
        router,
        request(
            Method::POST,
            "/api/admin/model",
            Some(manager),
            Some(model(provider_id, "private-rolled-back")),
        ),
    )
    .await;
    assert!(!status.is_success());
    assert!(
        cyder_database::catalog_v2::CatalogV2Repository::current_model_directory_names(
            database,
            provider_id
        )
        .await
        .unwrap()
        .is_empty()
    );
    let (status, _) = send(
        router,
        request(
            Method::POST,
            &format!("/api/admin/provider/{provider_id}/models/import"),
            Some(manager),
            Some(json!({"expected_provider_revision":0,"upstream_ids":["private-no-start"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(records(url).is_empty());
    diesel::sql_query("DROP TRIGGER operation_model_http_fault")
        .execute(&mut conn)
        .unwrap();
    let created = call(
        router,
        manager,
        Method::POST,
        "/api/admin/model",
        model(provider_id, "private-single-model"),
    )
    .await;
    let id = created["id"].as_i64().unwrap();
    let mut updated = model(provider_id, "private-single-model-renamed");
    updated.as_object_mut().unwrap().remove("provider_id");
    updated.as_object_mut().unwrap().remove("billing_profiles");
    updated["expected_revision"] = json!(0);
    call(
        router,
        manager,
        Method::PUT,
        &format!("/api/admin/model/{id}"),
        updated.clone(),
    )
    .await;
    let before = records(url).len();
    updated["expected_revision"] = json!(1);
    call(
        router,
        manager,
        Method::PUT,
        &format!("/api/admin/model/{id}"),
        updated.clone(),
    )
    .await;
    assert_eq!(
        records(url).len(),
        before,
        "single-model NOOP does not claim a commit"
    );
    updated["expected_revision"] = json!(0);
    assert_eq!(
        send(
            router,
            request(
                Method::PUT,
                &format!("/api/admin/model/{id}"),
                Some(manager),
                Some(updated)
            )
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let failed = provider::records(url)
        .into_iter()
        .filter(|(root, _)| root["kind"] == "MODEL_CREATE" || root["kind"] == "MODEL_UPDATE")
        .filter(|(_, stages)| stages == &["FAILED"])
        .collect::<Vec<_>>();
    assert!(
        failed
            .iter()
            .any(|(root, _)| root["kind"] == "MODEL_CREATE"
                && root["target"]["kind"] == "UNRESOLVED")
    );
    assert!(failed.iter().any(|(root,_)| root["kind"] == "MODEL_UPDATE" && root["target"]["requested_id"] == id));
    call(
        router,
        manager,
        Method::PUT,
        &format!("/api/admin/model/{id}/billing-profile/CONVERSATION"),
        json!({"expected_revision":0,"accounting_mode":"VALUATION_ONLY","rate_card_id":null}),
    )
    .await;
    let imported = call(router, manager, Method::POST, &format!("/api/admin/provider/{provider_id}/models/import"), json!({"expected_provider_revision":0,"upstream_ids":["private-import-one","","private-import-two"]})).await;
    assert_eq!(imported["results"][0]["status"], "CREATED");
    assert_eq!(imported["results"][1]["status"], "FAILED");
    assert_eq!(imported["results"][2]["status"], "CREATED");
    let one = imported["results"][0]["model_id"].as_i64().unwrap();
    let two = imported["results"][2]["model_id"].as_i64().unwrap();
    let roots = records(url);
    let import_parent = roots
        .iter()
        .find(|(root, _)| root["kind"] == "MODEL_IMPORT_COMMAND")
        .unwrap();
    assert_eq!(import_parent.1, ["STARTED", "FAILED"]);
    for (root, phases) in roots
        .iter()
        .filter(|(root, _)| root["kind"] == "MODEL_IMPORT")
    {
        assert_eq!(root["links"]["parent_operation_id"], import_parent.0["id"]);
        assert_eq!(phases, &["COMMITTED", "RUNTIME_SYNCHRONIZED"]);
    }
    let targets =
        json!([{"model_id":one,"expected_revision":0},{"model_id":two,"expected_revision":1}]);
    let batch = json!({"kind":"MODEL_STATE","targets":targets,"patch":{"is_enabled":false}});
    let before = records(url).len();
    call(
        router,
        manager,
        Method::POST,
        "/api/admin/model/batch-update/preview",
        batch.clone(),
    )
    .await;
    assert_eq!(records(url).len(), before);
    let applied = call(
        router,
        manager,
        Method::POST,
        "/api/admin/model/batch-update",
        batch,
    )
    .await;
    assert_eq!(applied["results"][0]["status"], "APPLIED");
    assert_eq!(applied["results"][1]["status"], "FAILED");
    let roots = records(url);
    let parent = roots
        .iter()
        .find(|(root, _)| root["kind"] == "MODEL_BATCH_COMMAND")
        .unwrap();
    assert_eq!(parent.1, ["STARTED", "FAILED"]);
    let child = roots
        .iter()
        .find(|(root, _)| root["kind"] == "MODEL_BATCH_UPDATE")
        .unwrap();
    assert_eq!(child.0["links"]["parent_operation_id"], parent.0["id"]);
    assert_eq!(child.1, ["COMMITTED", "RUNTIME_SYNCHRONIZED"]);
    state.fail_operation_catalog_sync_once_for_test();
    let failed = call(router, manager, Method::POST, "/api/admin/model/batch-update", json!({"kind":"MODEL_STATE","targets":[{"model_id":two,"expected_revision":0}],"patch":{"is_enabled":false}})).await;
    assert_eq!(failed["results"][0]["status"], "COMMITTED_SYNC_FAILED");
    let roots = records(url);
    assert_eq!(
        roots
            .iter()
            .filter(|(root, _)| root["kind"] == "MODEL_BATCH_UPDATE")
            .last()
            .unwrap()
            .1,
        ["COMMITTED", "COMMITTED_SYNC_FAILED"]
    );
    let logical = call(router, manager, Method::POST, "/api/admin/logical_model", json!({"public_name":"private-logical-model","description":null,"target_model_id":id,"is_enabled":false,"capability_policy":{"mode":"FOLLOW_TARGET"}})).await;
    let logical_id = logical["id"].as_i64().unwrap();
    call(router, manager, Method::PUT, &format!("/api/admin/logical_model/{logical_id}"), json!({"expected_revision":0,"public_name":"private-logical-model","description":"private-note","target_model_id":id,"is_enabled":false,"capability_policy":{"mode":"FOLLOW_TARGET"}})).await;
    call(
        router,
        manager,
        Method::DELETE,
        &format!("/api/admin/logical_model/{logical_id}"),
        json!({"expected_revision":1}),
    )
    .await;
    let patch_path = format!("/api/admin/provider/{provider_id}/request-patches");
    let patch = json!({"provider_id":provider_id,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.123,"description":"private-patch-note"}]});
    let created_patch = call(router, manager, Method::POST, &patch_path, patch.clone()).await;
    let patch_id = created_patch["variant"]["id"].as_i64().unwrap();
    let before = records(url).len();
    call(
        router,
        manager,
        Method::PUT,
        &format!("{patch_path}/{patch_id}"),
        patch.clone(),
    )
    .await;
    assert_eq!(
        records(url).len(),
        before,
        "patch NOOP does not claim a commit"
    );
    let mut changed = patch;
    changed["rules"][0]["value_json"] = json!(0.321);
    call(
        router,
        manager,
        Method::PUT,
        &format!("{patch_path}/{patch_id}"),
        changed,
    )
    .await;

    let model_patch_path = format!("/api/admin/provider/{provider_id}/models/{id}/request-patches");
    let model_patch = json!({"provider_id":provider_id,"request_contract":"CHAT_COMPLETIONS","model_id":id,"suffix":"private-model-suffix","enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.4,"description":null}]});
    let before = records(url).len();
    let preview = call(
        router,
        manager,
        Method::POST,
        &format!("{model_patch_path}/preview"),
        json!({"operation":"CREATE","input":model_patch}),
    )
    .await;
    assert_eq!(records(url).len(), before);
    let variant_id = preview["impact"]["root"]["id"].as_i64().unwrap();
    let accepted = call(router, manager, Method::POST, &format!("{model_patch_path}/apply"), json!({"operation":"CREATE","variant_id":variant_id,"input":model_patch,"contract_version":preview["impact"]["contract_version"],"state_fingerprint":preview["state_fingerprint"]})).await;
    assert_eq!(accepted["variant"]["id"], variant_id);
    let mut replacement = model_patch.clone();
    replacement["rules"][0]["value_json"] = json!(0.6);
    let preview = call(
        router,
        manager,
        Method::POST,
        &format!("{model_patch_path}/preview"),
        json!({"operation":"REPLACE","variant_id":variant_id,"input":replacement}),
    )
    .await;
    call(router, manager, Method::POST, &format!("{model_patch_path}/apply"), json!({"operation":"REPLACE","variant_id":variant_id,"input":replacement,"contract_version":preview["impact"]["contract_version"],"state_fingerprint":preview["state_fingerprint"]})).await;
    let preview = call(
        router,
        manager,
        Method::POST,
        &format!("{model_patch_path}/preview"),
        json!({"operation":"DELETE","variant_id":variant_id}),
    )
    .await;
    call(router, manager, Method::POST, &format!("{model_patch_path}/apply"), json!({"operation":"DELETE","variant_id":variant_id,"contract_version":preview["impact"]["contract_version"],"state_fingerprint":preview["state_fingerprint"]})).await;
    let (status, _) = send(
        router,
        request(
            Method::POST,
            &format!("{model_patch_path}/apply"),
            Some(manager),
            Some(json!({"operation":"FORGED","actor":{"role":"admin"}})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let attempts = provider::records(url)
        .into_iter()
        .filter(|(root, stages)| {
            root["kind"] == "REQUEST_PATCH_APPLY_COMMAND" && stages == &["FAILED"]
        })
        .collect::<Vec<_>>();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].0["target"]["kind"], "UNRESOLVED");
    call(
        router,
        manager,
        Method::DELETE,
        &format!("/api/admin/model/{id}"),
        json!({"expected_revision":1}),
    )
    .await;
    for (root, phases) in records(url) {
        assert_eq!(root["actor"]["identity"]["user_id"], manager_id);
        assert_eq!(root["actor"]["role"], "manager");
        if !root["kind"].as_str().unwrap().ends_with("_COMMAND") {
            assert_eq!(phases[0], "COMMITTED");
        }
        let encoded = root.to_string();
        for secret in [
            "private-",
            "temperature",
            "0.123",
            "0.321",
            "description",
            "upstream",
        ] {
            assert!(!encoded.contains(secret), "unsafe audit field {secret}");
        }
    }
    state.take_operation_actors_for_test();
}
