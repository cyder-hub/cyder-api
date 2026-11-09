use super::*;
use cyder_domain::user_group::{GroupAction, GroupModelRule, GroupRuleTarget};

fn path(name: &str) -> String {
    let mut url = reqwest::Url::parse("http://127.0.0.1/api/me/models/connection").unwrap();
    url.query_pairs_mut().append_pair("name", name);
    format!("{}?{}", url.path(), url.query().unwrap())
}
async fn command(router: &Router, access: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, value, _) = send(router, request(method, path, Some(access), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value["data"].clone()
}
async fn memberships(router: &Router, manager: &str, id: i64, groups: Value) {
    let url = format!("/api/admin/user/{id}/groups");
    let (s, v, _) = send(router, request(Method::GET, &url, Some(manager), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let current = v["data"]["group_ids"].as_array().unwrap();
    let wanted = groups.as_array().unwrap();
    let add = wanted
        .iter()
        .filter(|id| !current.contains(id))
        .cloned()
        .collect::<Vec<_>>();
    let remove = current
        .iter()
        .filter(|id| !wanted.contains(id))
        .cloned()
        .collect::<Vec<_>>();
    command(
        router,
        manager,
        Method::PATCH,
        &url,
        json!({"add_group_ids":add,"remove_group_ids":remove}),
    )
    .await;
}
async fn update_group(router: &Router, manager: &str, id: i64, default: &str, rules: Value) {
    let url = format!("/api/admin/user-groups/{id}");
    let (s, v, _) = send(router, request(Method::GET, &url, Some(manager), None)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    command(router,manager,Method::PUT,&url,json!({"expected_revision":v["data"]["state"]["revision"],"name":"Connection temporary access","description":null,"default_action":default,"is_enabled":true,"rules":rules})).await;
}
async fn connection(router: &Router, access: &str, name: &str, expected: StatusCode) -> Value {
    let (s, v, n) = send(
        router,
        request(Method::GET, &path(name), Some(access), None),
    )
    .await;
    assert_eq!(s, expected, "{name}: {v}");
    assert!(n);
    v
}
fn allow(target: GroupRuleTarget) -> GroupModelRule {
    GroupModelRule::try_new(GroupAction::Allow, target).unwrap()
}

pub(super) async fn verify(router: &Router, admin: &str, manager: &str, user: &str) {
    let provider=command(router,manager,Method::POST,"/api/admin/provider",json!({"name":"Connection Gemini","provider_key":"connection-gemini","channel_type":"GEMINI","channel_config":{"channel_type":"GEMINI","config":{"base_url_override":"http://127.0.0.1:9/SECRET_CONNECTION_UPSTREAM","use_proxy":false,"generation_api_policy":{"default_api":"generate_content","disabled_apis":[]}}}})).await;
    let provider_id = provider["id"].as_i64().unwrap();
    let capabilities = json!([
        "CONVERSATION",
        "COUNT_TOKENS",
        "IMAGE_GENERATION",
        "IMAGE_EDIT",
        "CONVERSATION_IMAGE_OUTPUT"
    ]);
    let profiles = [
        "CONVERSATION",
        "COUNT_TOKENS",
        "IMAGE_GENERATION",
        "IMAGE_EDIT",
    ]
    .map(|scene| json!({"scene":scene,"accounting_mode":"COST_ONLY","rate_card_id":null}));
    let model=command(router,manager,Method::POST,"/api/admin/model",json!({"provider_id":provider_id,"public_name":"org/中文-v1","upstream_model_name":"SECRET_CONNECTION_UPSTREAM_NAME","capabilities":capabilities,"is_enabled":true,"direct_access_enabled":true,"billing_profiles":profiles})).await;
    let model_id = model["id"].as_i64().unwrap();
    let direct = "connection-gemini/org/中文-v1";
    let mut logical_ids = vec![];
    for (name, policy) in [
        ("connection-one", json!({"mode":"FOLLOW_TARGET"})),
        ("connection-two", json!({"mode":"FOLLOW_TARGET"})),
        (
            "connection-count",
            json!({"mode":"ALLOW_ONLY","capabilities":["COUNT_TOKENS"]}),
        ),
    ] {
        let value=command(router,manager,Method::POST,"/api/admin/logical_model",json!({"public_name":name,"description":null,"target_model_id":model_id,"is_enabled":true,"capability_policy":policy})).await;
        logical_ids.push(value["id"].as_i64().unwrap());
    }
    let group = command(
        router,
        manager,
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"Connection temporary access","default_action":"ALLOW","rules":[]}),
    )
    .await;
    let group_id = group["state"]["id"].as_i64().unwrap();
    let mut saved = vec![];
    for access in [admin, manager, user] {
        let (s, me, _) = send(router, request(Method::GET, "/api/me", Some(access), None)).await;
        assert_eq!(s, StatusCode::OK);
        let id = me["data"]["user_id"].as_i64().unwrap();
        let (s, m, _) = send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{id}/groups"),
                Some(manager),
                None,
            ),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{m}");
        saved.push((id, m["data"]["group_ids"].clone()));
        memberships(router, manager, id, json!([group_id])).await;
        let result = connection(router, access, direct, StatusCode::OK).await;
        assert_eq!(result["data"]["name"], direct);
        assert_eq!(result["data"]["cells"].as_array().unwrap().len(), 7);
        for hidden in [
            "SECRET_CONNECTION",
            "base_url",
            "upstream_model",
            "api_key",
            "credential",
            "channel_config",
        ] {
            assert!(!result.to_string().contains(hidden), "{result}");
        }
        let cells = result["data"]["cells"].as_array().unwrap();
        assert!(cells.iter().any(|c| c["operation"] == "COUNT_TOKENS"
            && c["protocol"] == "GEMINI"
            && c["stream"] == false));
        for cell in cells
            .iter()
            .filter(|c| c["operation"] == "IMAGE_GENERATION" || c["operation"] == "IMAGE_EDIT")
        {
            assert_eq!(cell["protocol"], "OPENAI");
            assert_eq!(cell["stream"], false);
        }
        let native = cells
            .iter()
            .find(|c| c["protocol"] == "GEMINI" && c["operation"] == "CONVERSATION")
            .unwrap();
        assert_eq!(native["shapes"][1]["kind"], "GEMINI_IMAGE");
    }
    let count = connection(router, user, "connection-count", StatusCode::OK).await;
    assert_eq!(count["data"]["cells"].as_array().unwrap().len(), 1);
    let (_, dir, _) = send(
        router,
        request(Method::GET, "/api/me/models?limit=100", Some(user), None),
    )
    .await;
    assert!(!dir.to_string().contains("connection-count"));
    let suffix_input = json!({"provider_id":provider_id,"model_id":model_id,"request_contract":"GEMINI_GENERATE_CONTENT","suffix":"fast","enabled":true,"expose_in_models":true,"rules":[{"placement":"HEADER","target":"x-connection","operation":"SET","value_json":"static","description":null}]});
    let patch_root = format!("/api/admin/provider/{provider_id}/models/{model_id}/request-patches");
    let patch = command(
        router,
        manager,
        Method::POST,
        &patch_root,
        suffix_input.clone(),
    )
    .await;
    let patch_id = patch["variant"]["id"]
        .as_i64()
        .or_else(|| patch["id"].as_i64())
        .unwrap();
    for name in [format!("{direct}-fast"), "connection-one-fast".into()] {
        let result = connection(router, user, &name, StatusCode::OK).await;
        assert_eq!(result["data"]["cells"].as_array().unwrap().len(), 4);
        assert!(
            result["data"]["cells"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["operation"] == "CONVERSATION")
        );
    }
    let mut hidden = suffix_input.clone();
    hidden["expose_in_models"] = json!(false);
    command(
        router,
        manager,
        Method::PUT,
        &format!("{patch_root}/{patch_id}"),
        hidden,
    )
    .await;
    connection(router, user, "connection-one-fast", StatusCode::NOT_FOUND).await;
    connection(
        router,
        user,
        &format!("{direct}-fast"),
        StatusCode::NOT_FOUND,
    )
    .await;
    let logical_allow = json!([allow(GroupRuleTarget::LogicalModel(logical_ids[0]))]);
    update_group(router, manager, group_id, "DENY", logical_allow.clone()).await;
    connection(router, user, "connection-one", StatusCode::OK).await;
    let missing = connection(
        router,
        user,
        "connection-does-not-exist",
        StatusCode::NOT_FOUND,
    )
    .await;
    for name in [direct, "connection-two", "connection-count"] {
        assert_eq!(
            connection(router, user, name, StatusCode::NOT_FOUND).await,
            missing
        );
    }
    let (_, directory, _) = send(
        router,
        request(Method::GET, "/api/me/models?limit=100", Some(user), None),
    )
    .await;
    let row = directory["data"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["model_id"] == model_id)
        .unwrap();
    assert!(row["direct_name"].is_null());
    assert_eq!(row["logical_names"], json!(["connection-one"]));
    for target in [
        GroupRuleTarget::Provider(provider_id),
        GroupRuleTarget::Model(model_id),
    ] {
        let rules = json!([
            allow(GroupRuleTarget::LogicalModel(logical_ids[0])),
            GroupModelRule::try_new(GroupAction::Deny, target).unwrap()
        ]);
        update_group(router, manager, group_id, "DENY", rules).await;
        assert_eq!(
            connection(router, user, "connection-one", StatusCode::NOT_FOUND).await,
            missing
        );
    }
    update_group(
        router,
        manager,
        group_id,
        "DENY",
        json!([allow(GroupRuleTarget::Model(model_id))]),
    )
    .await;
    connection(router, user, direct, StatusCode::OK).await;
    assert_eq!(
        connection(router, user, "connection-one", StatusCode::NOT_FOUND).await,
        missing
    );
    update_group(router, manager, group_id, "ALLOW", json!([])).await;
    let logical=command(router,manager,Method::PUT,&format!("/api/admin/logical_model/{}",logical_ids[0]),json!({"expected_revision":0,"public_name":"connection-one","description":null,"target_model_id":model_id,"is_enabled":false,"capability_policy":{"mode":"FOLLOW_TARGET"}})).await;
    assert_eq!(logical["is_enabled"], false);
    assert_eq!(
        connection(router, user, "connection-one", StatusCode::NOT_FOUND).await,
        missing
    );
    // Real mutation publication: every new query sees disabled targets, then
    // the re-enabled target's new immutable version; no capability cache hit.
    let prior = connection(router, user, direct, StatusCode::OK).await;
    let model_url = format!("/api/admin/model/{model_id}");
    for (revision, enabled) in [(0, false), (1, true)] {
        command(router,manager,Method::PUT,&model_url,json!({"expected_revision":revision,"public_name":"org/中文-v1","upstream_model_name":"SECRET_CONNECTION_UPSTREAM_NAME","capabilities":capabilities,"default_image_tool_model_id":null,"is_enabled":enabled,"direct_access_enabled":true})).await;
        connection(
            router,
            user,
            direct,
            if enabled {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            },
        )
        .await;
        connection(
            router,
            user,
            "connection-two",
            if enabled {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            },
        )
        .await;
    }
    let current = connection(router, user, direct, StatusCode::OK).await;
    assert_ne!(
        prior["data"]["versions"]["physical_model"],
        current["data"]["versions"]["physical_model"]
    );
    let provider_url = format!("/api/admin/provider/{provider_id}");
    for (revision, enabled) in [(0, false), (1, true)] {
        command(router,manager,Method::PUT,&provider_url,json!({"expected_revision":revision,"name":"Connection Gemini","is_enabled":enabled,"credential_selection_mode":"QUEUE","channel_type":"GEMINI","channel_config":{"channel_type":"GEMINI","config":{"base_url_override":"http://127.0.0.1:9/SECRET_CONNECTION_UPSTREAM","use_proxy":false,"generation_api_policy":{"default_api":"generate_content","disabled_apis":[]}}}})).await;
        connection(
            router,
            user,
            direct,
            if enabled {
                StatusCode::OK
            } else {
                StatusCode::NOT_FOUND
            },
        )
        .await;
    }
    assert_eq!(
        connection(router, user, "�", StatusCode::NOT_FOUND).await,
        missing
    );
    for query in [
        "",
        "?name=",
        "?name=x&user_id=1",
        "?name=x&api_key_id=1",
        "?name=x&upstream_url=http%3A%2F%2Flocalhost",
        "?name=x&name=y",
        "?name=x%0A",
    ] {
        assert_eq!(
            send(
                router,
                request(
                    Method::GET,
                    &format!("/api/me/models/connection{query}"),
                    Some(user),
                    None
                )
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "{query}"
        );
    }
    assert_eq!(
        send(router, request(Method::GET, &path(direct), None, None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(
            router,
            request(Method::POST, &path(direct), Some(user), Some(json!({})))
        )
        .await
        .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    // Restore the fixture actors' exact prior group membership for later checks.
    for (id, groups) in saved {
        memberships(router, manager, id, groups).await;
    }
}
