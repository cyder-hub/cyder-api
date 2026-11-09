use super::*;
use crate::service::admin::model::import_models::{ImportModelStatus, ImportModelsRequest};

#[tokio::test]
async fn default_import_is_visible_to_allow_group_executes_without_wallet_and_respects_explicit_deny()
 {
    let upstream=MockUpstream::spawn(json!({"id":"import-chat","object":"chat.completion","created":1,"model":"Org/Imported-V1","choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}})).await;
    let fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "default-import-real-proxy.sqlite",
        ChannelType::NewApi,
        ChannelApiId::ChatCompletions,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    let provider = fixture
        .app_state
        .admin()
        .provider
        .get_provider(fixture.provider_id)
        .await
        .unwrap();
    let imported = fixture
        .app_state
        .admin()
        .model
        .import_models(
            fixture.provider_id,
            ImportModelsRequest {
                expected_provider_revision: provider.revision,
                upstream_ids: vec!["Org/Imported-V1".into()],
            },
        )
        .await
        .unwrap();
    assert_eq!(imported.results[0].status, ImportModelStatus::Created);
    let model_id = imported.results[0].model_id.unwrap();
    let public = format!("{}/Org/Imported-V1", provider.provider_key);
    assert!(upstream.requests().await.is_empty());
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", fixture.downstream_key)).unwrap(),
    );
    let (directory, _) = fixture
        .request(Method::GET, "/openai/models", headers, Body::empty())
        .await;
    let (status, body) = consume(directory).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["id"] == public)
    );
    let before = user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let request = json!({"model":public,"messages":[{"role":"user","content":"imported model"}],"stream":false});
    let (response, request_id) = fixture
        .post_json("/openai/chat/completions", request.clone())
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    fixture
        .assert_native_terminal(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let summary = fixture.request_summary(&request_id).await;
    let detail = cyder_database::query::RequestQueryRepository::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    assert_eq!(summary.record.model_id, Some(model_id));
    assert!(detail.tools.is_empty());
    let profile = detail.history.primary.as_ref().unwrap();
    assert!(!profile.accounting_mode.requires_wallet());
    assert_eq!(profile.rate_card_version_id, None);
    assert_eq!(summary.data.primary_amount_picos, 0);
    assert_eq!(summary.data.primary_pricing_status, "UNRATED");
    let after = user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(upstream.requests().await.len(), 1);
    let wire: Value = serde_json::from_slice(&upstream.requests().await[0].body).unwrap();
    assert_eq!(wire["model"], "Org/Imported-V1");
    fixture
        .replace_access_group(
            GroupAction::Allow,
            vec![GroupModelRule {
                effect: GroupAction::Deny,
                target: GroupRuleTarget::Model(model_id),
            }],
        )
        .await;
    let (response, denied_id) = fixture.post_json("/openai/chat/completions", request).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    fixture
        .assert_native_terminal(&denied_id, "CONVERSATION", "ERROR", false)
        .await;
    assert_eq!(upstream.requests().await.len(), 1);
    fixture.close().await;
    upstream.stop().await;
}
