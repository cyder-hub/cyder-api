use super::*;
use crate::proxy::direct_execution_regression::images::channel_config;
use crate::service::admin::{
    logical_model::{CreateLogicalModelInput, UpdateLogicalModelInput},
    provider::BootstrapProviderCommand,
};
use base64::Engine;
use cyder_database::user_group::GroupDraft;
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId},
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    logical_model::capability::CapabilityLogicalModelDraft,
    model::LogicalCapabilityPolicy,
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
    user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
};

#[tokio::test]
async fn logical_only_access_matches_four_protocol_directories_execution_and_deny_rules() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "id":"chat_1","object":"chat.completion","created":1,"model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "logical-only-four-protocols.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    let mut logicals = Vec::new();
    for name in ["logical-only-public", "ungranted-sibling"] {
        logicals.push(
            fixture
                .app_state()
                .admin()
                .logical_model
                .create(CreateLogicalModelInput {
                    public_name: name.into(),
                    description: None,
                    target_model_id: fixture.physical_model_id(),
                    is_enabled: true,
                    capability_policy: LogicalCapabilityPolicy::FollowTarget,
                })
                .await
                .unwrap(),
        );
    }
    let allow = GroupModelRule {
        effect: GroupAction::Allow,
        target: GroupRuleTarget::LogicalModel(logicals[0].id),
    };
    fixture
        .replace_access_group(GroupAction::Deny, vec![allow.clone()])
        .await;
    let cases = [
        (
            DownstreamProtocol::Openai,
            "/openai/chat/completions",
            serde_json::json!({"model":"logical-only-public","messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            DownstreamProtocol::Responses,
            "/responses",
            serde_json::json!({"model":"logical-only-public","input":"hello"}),
        ),
        (
            DownstreamProtocol::Anthropic,
            "/anthropic/messages",
            serde_json::json!({"model":"logical-only-public","max_tokens":64,"messages":[{"role":"user","content":"hello"}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            "/gemini/models/logical-only-public:generateContent",
            serde_json::json!({"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
        ),
    ];
    for (protocol, path, body) in &cases {
        let (response, _) = directory_request(
            &fixture,
            *protocol,
            "/models",
            bearer_headers(fixture.downstream_key()),
            None,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let directory = json_body(response).await.to_string();
        assert!(
            directory.contains("logical-only-public"),
            "{protocol:?}: {directory}"
        );
        assert!(!directory.contains("ungranted-sibling"));
        assert!(!directory.contains(fixture.requested_model()));
        let (response, request_id) = fixture.post_json(path, body.clone()).await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "{protocol:?}: {}",
            json_body(response).await
        );
        fixture
            .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
            .await;
    }
    assert_eq!(upstream.requests().await.len(), 4);
    for target in [
        GroupRuleTarget::Provider(fixture.provider_id()),
        GroupRuleTarget::Model(fixture.physical_model_id()),
        GroupRuleTarget::LogicalModel(logicals[0].id),
    ] {
        fixture
            .replace_access_group(
                GroupAction::Deny,
                vec![
                    allow.clone(),
                    GroupModelRule {
                        effect: GroupAction::Deny,
                        target,
                    },
                ],
            )
            .await;
        for (protocol, path, body) in &cases {
            let (response, _) = directory_request(
                &fixture,
                *protocol,
                "/models",
                bearer_headers(fixture.downstream_key()),
                None,
            )
            .await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                !json_body(response)
                    .await
                    .to_string()
                    .contains("logical-only-public")
            );
            let (response, _) = fixture.post_json(path, body.clone()).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{protocol:?}");
        }
    }
    // A physical grant never grants the Logical name in reverse.
    fixture
        .replace_access_group(
            GroupAction::Deny,
            vec![GroupModelRule {
                effect: GroupAction::Allow,
                target: GroupRuleTarget::Model(fixture.physical_model_id()),
            }],
        )
        .await;
    let (denied, _) = fixture.post_json(cases[0].1, cases[0].2.clone()).await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    fixture
        .replace_access_group(GroupAction::Deny, vec![allow])
        .await;
    let (direct, _) = fixture.post_json("/openai/chat/completions", serde_json::json!({"model":fixture.requested_model(),"messages":[{"role":"user","content":"direct"}]})).await;
    assert_eq!(direct.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        upstream.requests().await.len(),
        4,
        "denied calls must never dispatch"
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn logical_target_switch_passes_silent_denial_until_explicit_target_deny() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "id":"chat_1","object":"chat.completion","created":1,
        "model":"upstream-image-model",
        "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
        "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
    })).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "group-target-switch.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    let logical = fixture
        .app_state()
        .admin()
        .logical_model
        .create(CreateLogicalModelInput {
            public_name: "group-switch-public".into(),
            description: None,
            target_model_id: fixture.physical_model_id(),
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
        })
        .await
        .unwrap();
    let membership = fixture
        .app_state()
        .user_group_admin()
        .membership(fixture.downstream_user_id())
        .await
        .unwrap();
    let group = fixture
        .app_state()
        .user_group_admin()
        .get(membership.group_ids[0])
        .await
        .unwrap();
    fixture
        .app_state()
        .user_group_admin()
        .update(
            group.state.id,
            group.state.revision,
            GroupDraft {
                name: group.state.name,
                description: group.state.description,
                default_action: GroupAction::Deny,
                is_enabled: true,
                rules: vec![GroupModelRule {
                    effect: GroupAction::Allow,
                    target: GroupRuleTarget::LogicalModel(logical.id),
                }],
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;

    let before_explain = fixture
        .app_state()
        .admin()
        .logical_model
        .availability(
            fixture.app_state().user_model_access(),
            logical.id,
            Some(fixture.downstream_key_id()),
        )
        .await
        .unwrap();
    assert_eq!(before_explain.group_access_allowed, Some(true));

    let path = "/models/group-switch-public";
    let (listed, _) = directory_request(
        &fixture,
        DownstreamProtocol::Openai,
        path,
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let (accepted, _) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            serde_json::json!({
                "model":"group-switch-public","messages":[{"role":"user","content":"hello"}]
            }),
        )
        .await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let _ = json_body(accepted).await;

    let target = fixture
        .app_state()
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id: fixture.provider_id(),
            public_name: "new-target".into(),
            upstream_model_name: "upstream-new-target".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
        })
        .await
        .unwrap();
    fixture
        .app_state()
        .admin()
        .logical_model
        .update(
            logical.id,
            UpdateLogicalModelInput {
                expected_revision: logical.revision,
                draft: CapabilityLogicalModelDraft {
                    public_name: logical.public_name,
                    target_model_id: target.id,
                    is_enabled: true,
                    capability_policy: LogicalCapabilityPolicy::FollowTarget,
                    description: logical.description,
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let after_explain = fixture
        .app_state()
        .admin()
        .logical_model
        .availability(
            fixture.app_state().user_model_access(),
            logical.id,
            Some(fixture.downstream_key_id()),
        )
        .await
        .unwrap();
    assert_eq!(after_explain.group_access_allowed, Some(true));
    let (listed, _) = directory_request(
        &fixture,
        DownstreamProtocol::Openai,
        path,
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    let (accepted, request_id) = fixture.post_json("/openai/v1/chat/completions",
        serde_json::json!({"model":"group-switch-public","messages":[{"role":"user","content":"new target"}]})).await;
    assert_eq!(accepted.status(), StatusCode::OK);
    let _ = json_body(accepted).await;
    assert_eq!(
        fixture.request_summary(&request_id).await.record.status,
        "SUCCESS"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&upstream.requests().await[1].body).unwrap()["model"],
        "upstream-new-target"
    );
    let group = fixture
        .app_state()
        .user_group_admin()
        .get(group.state.id)
        .await
        .unwrap();
    fixture
        .app_state()
        .user_group_admin()
        .update(
            group.state.id,
            group.state.revision,
            GroupDraft {
                name: group.state.name,
                description: group.state.description,
                default_action: GroupAction::Deny,
                is_enabled: true,
                rules: vec![
                    GroupModelRule {
                        effect: GroupAction::Allow,
                        target: GroupRuleTarget::LogicalModel(logical.id),
                    },
                    GroupModelRule {
                        effect: GroupAction::Deny,
                        target: GroupRuleTarget::Model(target.id),
                    },
                ],
            },
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    let denied_explain = fixture
        .app_state()
        .admin()
        .logical_model
        .availability(
            fixture.app_state().user_model_access(),
            logical.id,
            Some(fixture.downstream_key_id()),
        )
        .await
        .unwrap();
    assert_eq!(denied_explain.group_access_allowed, Some(false));
    let (hidden, _) = directory_request(
        &fixture,
        DownstreamProtocol::Openai,
        path,
        bearer_headers(fixture.downstream_key()),
        None,
    )
    .await;
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    let (denied, _) = fixture
        .post_json(
            "/openai/v1/chat/completions",
            serde_json::json!({
                "model":"group-switch-public","messages":[{"role":"user","content":"again"}]
            }),
        )
        .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(upstream.requests().await.len(), 2);
    fixture.close().await;
    upstream.stop().await;
}

async fn local_get(
    fixture: &ImageRouterFixture,
    upstream: &MockUpstream,
    path: &str,
    headers: HeaderMap,
    observer: Option<crate::logging::TestEventObserver>,
) -> (Response, String) {
    let before = upstream.requests().await.len();
    let result = fixture
        .request_with_observer(Method::GET, path, headers, Body::empty(), observer)
        .await;
    assert_eq!(
        upstream.requests().await.len(),
        before,
        "directory hit upstream: {path}"
    );
    result
}

async fn seed_mixed_directory(fixture: &ImageRouterFixture) -> (Vec<String>, String, i64) {
    let provider_id = fixture.provider_id();
    for name in ["a", "z", "colon:variant", "hidden"] {
        fixture
            .app_state()
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id,
                public_name: name.into(),
                upstream_model_name: format!("upstream-{name}"),
                is_enabled: true,
                direct_access_enabled: name != "hidden",
                capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
                default_image_tool_model_id: None,
                billing_profiles: Vec::new(),
            })
            .await
            .unwrap();
    }
    let logical = fixture
        .app_state()
        .admin()
        .logical_model
        .create(CreateLogicalModelInput {
            public_name: "logical-variant".into(),
            description: None,
            target_model_id: fixture.physical_model_id(),
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
        })
        .await
        .unwrap();
    fixture
        .app_state()
        .admin()
        .request_patch
        .create_variant(
            provider_id,
            Some(fixture.physical_model_id()),
            RequestPatchVariantInput {
                provider_id,
                request_contract: ApiRequestContractId::GeminiGenerateContent,
                model_id: Some(fixture.physical_model_id()),
                suffix: Some("variant".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: "x-directory-variant".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(serde_json::json!("yes"))),
                    description: None,
                }],
            },
        )
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let prefix = fixture.requested_model().split('/').next().unwrap();
    let mut ids = vec![
        format!("{prefix}/a"),
        format!("{prefix}/z"),
        format!("{prefix}/colon:variant"),
        fixture.requested_model().to_owned(),
        format!("{}-variant", fixture.requested_model()),
        "logical-variant".into(),
        "logical-variant-variant".into(),
    ];
    ids.sort();
    (ids, format!("{prefix}/hidden"), logical.id)
}

#[tokio::test]
async fn downstream_api_directory_native_client_paths_and_selection_golden() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-directory-clients.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let key = fixture.downstream_key();
    let openai = local_get(
        &fixture,
        &upstream,
        "/openai/models",
        bearer_headers(key),
        None,
    )
    .await
    .0;
    assert_eq!(openai.status(), StatusCode::OK);
    let openai = json_body(openai).await;
    let model_id = fixture.requested_model();
    let owner = model_id.split('/').next().unwrap();
    assert_eq!(
        openai,
        serde_json::json!({"object":"list","data":[{
            "id":model_id,"object":"model","created":0,"owned_by":owner
        }]})
    );
    let aggregate_openai = local_get(&fixture, &upstream, "/models", bearer_headers(key), None)
        .await
        .0;
    assert_eq!(json_body(aggregate_openai).await, openai);

    let mut anthropic = HeaderMap::new();
    anthropic.insert("x-api-key", HeaderValue::from_str(key).unwrap());
    anthropic.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
    let explicit = local_get(
        &fixture,
        &upstream,
        "/anthropic/v1/models",
        anthropic.clone(),
        None,
    )
    .await
    .0;
    assert_eq!(explicit.status(), StatusCode::OK);
    let native = json_body(explicit).await;
    assert_eq!(
        native,
        serde_json::json!({
            "data":[{"id":model_id,"type":"model","display_name":model_id,
                      "created_at":"1970-01-01T00:00:00Z","capabilities":null,
                      "max_input_tokens":null,"max_tokens":null}],
            "has_more":false,"first_id":model_id,"last_id":model_id
        })
    );
    let aggregate = local_get(&fixture, &upstream, "/v1/models", anthropic, None)
        .await
        .0;
    assert_eq!(json_body(aggregate).await, native);
    let mut no_version = HeaderMap::new();
    no_version.insert("x-api-key", HeaderValue::from_str(key).unwrap());
    let no_version_response = local_get(&fixture, &upstream, "/models", no_version, None)
        .await
        .0;
    assert_eq!(json_body(no_version_response).await, native);

    let mut gemini = HeaderMap::new();
    gemini.insert("x-goog-api-key", HeaderValue::from_str(key).unwrap());
    let google = local_get(
        &fixture,
        &upstream,
        "/gemini/v1beta/models",
        gemini.clone(),
        None,
    )
    .await
    .0;
    assert_eq!(google.status(), StatusCode::OK);
    let google = json_body(google).await;
    assert_eq!(
        google,
        serde_json::json!({"models":[{
            "name":format!("models/{model_id}"),"baseModelId":model_id,
            "version":"unknown","displayName":model_id,
            "supportedGenerationMethods":["generateContent","streamGenerateContent"]
        }]})
    );
    let aggregate_google = local_get(&fixture, &upstream, "/v1beta/models", gemini, None)
        .await
        .0;
    assert_eq!(json_body(aggregate_google).await, google);
    for path in ["/gemini/v1beta/models", "/v1beta/models"] {
        let response = local_get(&fixture, &upstream, path, bearer_headers(key), None)
            .await
            .0;
        assert_eq!(json_body(response).await, google);
    }
    let bearer_query = local_get(
        &fixture,
        &upstream,
        &format!("/models?key={key}"),
        bearer_headers(key),
        None,
    )
    .await
    .0;
    assert_eq!(json_body(bearer_query).await, openai);

    let mut conflict = HeaderMap::new();
    conflict.insert("x-api-key", HeaderValue::from_str(key).unwrap());
    conflict.insert("x-goog-api-key", HeaderValue::from_str(key).unwrap());
    let response = local_get(&fixture, &upstream, "/models", conflict, None)
        .await
        .0;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        json_body(response).await,
        serde_json::json!({
            "error": {"message":"The model directory protocol hints conflict.",
                      "type":"invalid_request_error","param":null,"code":"invalid_request_error"}
        })
    );
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_directory_pages_visibility_tokens_and_facts() {
    let upstream = MockUpstream::spawn(serde_json::json!({})).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-directory-pages.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let (expected, hidden, logical_id) = seed_mixed_directory(&fixture).await;
    let key = fixture.downstream_key();
    let mut request_ids = Vec::new();
    let mut anthropic_headers = HeaderMap::new();
    anthropic_headers.insert("x-api-key", HeaderValue::from_str(key).unwrap());
    let mut ids = Vec::new();
    let mut after: Option<String> = None;
    let mut first_page = Vec::new();
    for _ in 0..expected.len() + 1 {
        let path = after.as_ref().map_or_else(
            || "/v1/models?limit=2".to_owned(),
            |id| format!("/v1/models?limit=2&after_id={id}"),
        );
        let observer = crate::logging::TestEventObserver::default();
        let (response, request_id) = local_get(
            &fixture,
            &upstream,
            &path,
            anthropic_headers.clone(),
            Some(observer.clone()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        request_ids.push(request_id);
        let body = json_body(response).await;
        let page = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        if first_page.is_empty() {
            first_page = page.clone();
        }
        ids.extend(page.clone());
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].field("downstream_protocol"), Some("anthropic"));
        assert_eq!(completed[0].field("downstream_http_status"), Some("200"));
        if body["has_more"] == false {
            break;
        }
        after = page.last().cloned();
    }
    assert_eq!(ids, expected);
    assert_eq!(first_page, expected[..2]);
    let before = format!(
        "/anthropic/models?limit=2&before_id={}",
        expected.last().unwrap()
    );
    let (response, request_id) =
        local_get(&fixture, &upstream, &before, anthropic_headers, None).await;
    request_ids.push(request_id);
    assert_eq!(response.status(), StatusCode::OK);
    let before_page = json_body(response).await;
    assert_eq!(before_page["data"][0]["id"], expected[expected.len() - 3]);
    assert_eq!(before_page["data"][1]["id"], expected[expected.len() - 2]);

    let mut gemini_headers = HeaderMap::new();
    gemini_headers.insert("x-goog-api-key", HeaderValue::from_str(key).unwrap());
    let mut gemini_ids = Vec::new();
    let mut token: Option<String> = None;
    let mut first_token = None;
    for _ in 0..expected.len() + 1 {
        let path = token.as_ref().map_or_else(
            || "/gemini/v1beta/models?pageSize=2".to_owned(),
            |token| format!("/v1beta/models?pageSize=2&pageToken={token}"),
        );
        let observer = crate::logging::TestEventObserver::default();
        let (response, request_id) = local_get(
            &fixture,
            &upstream,
            &path,
            gemini_headers.clone(),
            Some(observer.clone()),
        )
        .await;
        request_ids.push(request_id);
        assert_eq!(response.status(), StatusCode::OK);
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].field("downstream_protocol"), Some("gemini"));
        assert_eq!(completed[0].field("downstream_http_status"), Some("200"));
        let body = json_body(response).await;
        gemini_ids.extend(
            body["models"]
                .as_array()
                .unwrap()
                .iter()
                .map(|model| model["baseModelId"].as_str().unwrap().to_owned()),
        );
        token = body
            .get("nextPageToken")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if first_token.is_none() {
            first_token = token.clone();
        }
        if token.is_none() {
            break;
        }
    }
    assert_eq!(gemini_ids, expected);
    let first_token = first_token.unwrap();
    let token_payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&first_token)
        .unwrap();
    assert!(!String::from_utf8(token_payload).unwrap().contains(&hidden));
    let (reused, request_id) = local_get(
        &fixture,
        &upstream,
        &format!("/gemini/models?pageSize=2&pageToken={first_token}"),
        gemini_headers.clone(),
        None,
    )
    .await;
    request_ids.push(request_id);
    assert_eq!(reused.status(), StatusCode::OK);
    assert_eq!(
        json_body(reused).await["models"][0]["baseModelId"],
        expected[2]
    );
    for id in &expected {
        let (detail, request_id) = local_get(
            &fixture,
            &upstream,
            &format!("/models/{id}"),
            bearer_headers(key),
            None,
        )
        .await;
        request_ids.push(request_id);
        assert_eq!(detail.status(), StatusCode::OK, "{id}");
        assert_eq!(json_body(detail).await["id"], id.as_str());
    }
    for id in [&hidden, "not-a-model"] {
        let observer = crate::logging::TestEventObserver::default();
        let (detail, request_id) = local_get(
            &fixture,
            &upstream,
            &format!("/models/{id}"),
            bearer_headers(key),
            Some(observer.clone()),
        )
        .await;
        request_ids.push(request_id);
        assert_eq!(detail.status(), StatusCode::NOT_FOUND);
        let body = json_body(detail).await;
        assert_eq!(body["error"]["code"], "model_not_found");
        assert!(!body.to_string().contains(&hidden));
        let completed = observer.events_for("proxy.request_completed");
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].field("downstream_protocol"), Some("openai"));
        assert_eq!(completed[0].field("downstream_http_status"), Some("404"));
    }

    let different = fixture.issue_user_key("directory-other-key").await;
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let mut different_headers = HeaderMap::new();
    different_headers.insert(
        "x-goog-api-key",
        HeaderValue::from_str(&different.api_key).unwrap(),
    );
    let (different_response, different_id) = local_get(
        &fixture,
        &upstream,
        &format!("/v1beta/models?pageSize=2&pageToken={first_token}"),
        different_headers,
        None,
    )
    .await;
    request_ids.push(different_id);
    assert_eq!(different_response.status(), StatusCode::BAD_REQUEST);

    let logical = fixture
        .app_state()
        .admin()
        .logical_model
        .get(logical_id)
        .await
        .unwrap();
    fixture
        .app_state()
        .admin()
        .logical_model
        .update(
            logical_id,
            UpdateLogicalModelInput {
                expected_revision: logical.revision,
                draft: CapabilityLogicalModelDraft {
                    public_name: "logical-renamed".into(),
                    target_model_id: logical.target_model_id,
                    is_enabled: true,
                    capability_policy: LogicalCapabilityPolicy::FollowTarget,
                    description: logical.description,
                },
            },
        )
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let (stale, stale_id) = local_get(
        &fixture,
        &upstream,
        &format!("/v1beta/models?pageSize=2&pageToken={first_token}"),
        gemini_headers.clone(),
        None,
    )
    .await;
    request_ids.push(stale_id);
    assert_eq!(stale.status(), StatusCode::BAD_REQUEST);

    let (fresh, fresh_id) = local_get(
        &fixture,
        &upstream,
        "/v1beta/models?pageSize=2",
        gemini_headers.clone(),
        None,
    )
    .await;
    request_ids.push(fresh_id);
    assert_eq!(fresh.status(), StatusCode::OK);
    let fresh_token = json_body(fresh).await["nextPageToken"]
        .as_str()
        .unwrap()
        .to_owned();

    fixture.revoke_group_access().await;
    let (revoked, revoked_id) = local_get(
        &fixture,
        &upstream,
        &format!("/v1beta/models?pageSize=2&pageToken={fresh_token}"),
        gemini_headers.clone(),
        None,
    )
    .await;
    request_ids.push(revoked_id);
    assert_eq!(revoked.status(), StatusCode::BAD_REQUEST);
    fixture.app_state().flush_request_records().await;
    for request_id in request_ids {
        assert!(
            RequestQueryRepository::get_request(fixture.database(), request_id)
                .await
                .is_err()
        );
    }
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn downstream_api_directory_gemini_name_is_reusable_with_models_provider_and_colon_id() {
    let upstream = MockUpstream::spawn(serde_json::json!({
        "candidates":[{"index":0,"finishReason":"STOP","content":{"role":"model","parts":[{"text":"ok"}]}}],
        "usageMetadata":{"promptTokenCount":1,"candidatesTokenCount":1,"totalTokenCount":2}
    })).await;
    let fixture = ImageRouterFixture::new_for_default_conversation(
        "downstream-api-directory-models-provider.sqlite",
        ChannelType::Gemini,
        &upstream.base_url,
    )
    .await;
    let provider_id = fixture.database().id_generator().generate_id();
    fixture
        .app_state()
        .admin()
        .provider
        .bootstrap_provider_persist(BootstrapProviderCommand {
            provider_id,
            provider_key: "models".into(),
            name: "Models provider".into(),
            channel_type: ChannelType::Gemini,
            channel_config: channel_config(ChannelType::Gemini, "https://images.example"),
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential: "models-provider-secret".into(),
            credential_description: None,
        })
        .await
        .unwrap();
    fixture
        .app_state()
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: "nested:colon".into(),
            upstream_model_name: "upstream-nested".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
        })
        .await
        .unwrap();
    fixture
        .app_state()
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id,
            public_name: "模型".into(),
            upstream_model_name: "upstream-unicode".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
        })
        .await
        .unwrap();
    fixture.app_state().catalog().clear_cache().await;
    fixture.app_state().catalog().reload().await;
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-goog-api-key",
        HeaderValue::from_str(fixture.downstream_key()).unwrap(),
    );
    let (list, _) = local_get(&fixture, &upstream, "/v1beta/models", headers.clone(), None).await;
    assert_eq!(list.status(), StatusCode::OK);
    let list = json_body(list).await;
    let model = list["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["baseModelId"] == "models/nested:colon")
        .unwrap();
    assert_eq!(model["name"], "models/models/nested:colon");
    let name = model["name"].as_str().unwrap();
    for path in [
        format!("/v1beta/{name}"),
        "/v1beta/models/models%2Fnested%3Acolon".into(),
    ] {
        let (detail, _) = local_get(&fixture, &upstream, &path, headers.clone(), None).await;
        assert_eq!(detail.status(), StatusCode::OK, "{path}");
        assert_eq!(json_body(detail).await, model.clone());
    }
    let (duplicate_prefix, _) = local_get(
        &fixture,
        &upstream,
        "/v1beta/models/models/models/nested:colon",
        headers.clone(),
        None,
    )
    .await;
    assert_eq!(duplicate_prefix.status(), StatusCode::NOT_FOUND);
    let (unicode, _) = local_get(
        &fixture,
        &upstream,
        "/v1beta/models/models/%E6%A8%A1%E5%9E%8B",
        headers.clone(),
        None,
    )
    .await;
    assert_eq!(unicode.status(), StatusCode::OK);
    assert_eq!(json_body(unicode).await["baseModelId"], "models/模型");
    let (nul, _) = local_get(
        &fixture,
        &upstream,
        "/v1beta/models/models/%00",
        headers.clone(),
        None,
    )
    .await;
    assert_eq!(nul.status(), StatusCode::BAD_REQUEST);
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let (action, _) = fixture
        .request(
            Method::POST,
            &format!("/v1beta/{name}:generateContent"),
            headers,
            Body::from(r#"{"contents":[{"role":"user","parts":[{"text":"hi"}]}]}"#),
        )
        .await;
    assert_eq!(action.status(), StatusCode::OK);
    assert_eq!(
        json_body(action).await["candidates"][0]["content"]["parts"][0]["text"],
        "ok"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    fixture.close().await;
    upstream.stop().await;
}
