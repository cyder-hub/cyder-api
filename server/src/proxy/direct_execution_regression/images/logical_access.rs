use super::*;
use crate::service::admin::logical_model::UpdateLogicalModelInput;
use cyder_domain::logical_model::capability::CapabilityLogicalModelDraft;

#[tokio::test]
async fn logical_only_primary_does_not_authorize_its_independent_hosted_image_tool() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let mut fixture = ImageRouterFixture::new_for_conversation_api_with_capabilities(
        "logical-only-independent-tool.sqlite",
        ChannelType::Xai,
        ChannelApiId::Responses,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Conversation]),
    )
    .await;
    fixture
        .create_and_select_hosted_image_tool("ungranted-image-tool")
        .await;
    let id = fixture
        .create_follow_target_logical("logical-only-tool-primary")
        .await;
    fixture.allow_only_logical(id).await;
    let (response, request_id) = fixture.post_json("/openai/responses", json!({
        "model":fixture.requested_model, "input":"draw", "tools":[{"type":"image_generation"}],
    })).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(upstream.requests().await.is_empty());
    fixture
        .assert_v20(&request_id, "CONVERSATION", "ERROR", false)
        .await;
    fixture.close().await;
    upstream.stop().await;
}

#[tokio::test]
async fn logical_only_rebinding_after_dispatch_preserves_old_identity_and_new_calls_follow_target()
{
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
    let upstream = axum::Router::new().fallback(any({
        let started = Arc::clone(&started);
        let release = Arc::clone(&release);
        let captured = Arc::clone(&captured);
        move |axum::Json(body): axum::Json<Value>| {
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            let captured = Arc::clone(&captured);
            async move {
                let first = {
                    let mut rows = captured.lock().await;
                    rows.push(body);
                    rows.len() == 1
                };
                if first {
                    started.notify_one();
                    release.notified().await;
                }
                axum::Json(json!({"created":1,"data":[{"url":"https://images.example.invalid/final.png"}]}))
            }
        }
    }));
    let upstream_task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let mut fixture = ImageRouterFixture::new(
        "logical-only-frozen-rebind.sqlite",
        ChannelType::NewApi,
        &base_url,
        image_capabilities(),
    )
    .await;
    let logical_id = fixture
        .create_follow_target_logical("logical-only-frozen")
        .await;
    fixture.allow_only_logical(logical_id).await;
    let old_model_id = fixture.physical_model_id;
    let target = fixture
        .app_state
        .admin()
        .model
        .create_model(CreateModelInput {
            provider_id: fixture.provider_id,
            public_name: "new-target".into(),
            upstream_model_name: "new-upstream".into(),
            is_enabled: true,
            direct_access_enabled: false,
            capabilities: image_capabilities(),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        })
        .await
        .unwrap();
    let logical = fixture
        .app_state
        .admin()
        .logical_model
        .get(logical_id)
        .await
        .unwrap();
    let fixture = Arc::new(fixture);
    let dispatched = started.notified();
    let caller = Arc::clone(&fixture);
    let pending = tokio::spawn(async move {
        caller
            .post_json(
                "/openai/images/generations",
                json!({"model":caller.requested_model,"prompt":"old identity"}),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), dispatched)
        .await
        .expect("old target must dispatch before rebinding");
    fixture
        .app_state
        .admin()
        .logical_model
        .update(
            logical_id,
            UpdateLogicalModelInput {
                expected_revision: logical.revision,
                draft: CapabilityLogicalModelDraft {
                    public_name: logical.public_name,
                    description: logical.description,
                    target_model_id: target.id,
                    is_enabled: true,
                    capability_policy: LogicalCapabilityPolicy::FollowTarget,
                },
            },
        )
        .await
        .unwrap();
    release.notify_one();
    let (response, old_request_id) = pending.await.unwrap();
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let old = fixture.request_summary(&old_request_id).await;
    assert_eq!(old.requested_model_name, "logical-only-frozen");
    assert_eq!(
        old.upstream_model_name.as_deref(),
        Some("upstream-image-model")
    );
    assert_eq!(
        QueryV2Repository::load_cost_components(fixture.database(), old.record_id)
            .await
            .unwrap()[0]
            .model_id,
        old_model_id
    );
    fixture
        .assert_v20(&old_request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (response, new_request_id) = fixture
        .post_json(
            "/openai/images/generations",
            json!({"model":fixture.requested_model,"prompt":"new identity"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let new = fixture.request_summary(&new_request_id).await;
    assert_eq!(new.upstream_model_name.as_deref(), Some("new-upstream"));
    assert_eq!(
        QueryV2Repository::load_cost_components(fixture.database(), new.record_id)
            .await
            .unwrap()[0]
            .model_id,
        target.id
    );
    let calls = captured.lock().await;
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["model"], "upstream-image-model");
    assert_eq!(calls[1]["model"], "new-upstream");
    drop(calls);
    let fixture = Arc::try_unwrap(fixture).unwrap_or_else(|_| panic!("fixture still shared"));
    fixture.close().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}
