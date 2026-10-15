use super::*;
use cyder_database::credit_account::CreditAccountRepository;

fn all_siliconflow_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([
        ModelCapability::Conversation,
        ModelCapability::ImageGeneration,
        ModelCapability::ImageEdit,
        ModelCapability::Embedding,
        ModelCapability::Rerank,
    ])
}

fn fixture_value(path: &str) -> Value {
    let bytes = match path {
        "chat" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-chat-response.json"
        ))
        .as_slice(),
        "messages" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-messages-response.json"
        ))
        .as_slice(),
        "embeddings" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-embeddings-response.json"
        ))
        .as_slice(),
        "rerank" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-rerank-response.json"
        ))
        .as_slice(),
        "images" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-images-response.json"
        ))
        .as_slice(),
        _ => panic!("unknown fixture"),
    };
    serde_json::from_slice(bytes).unwrap()
}

async fn assert_rated_settlement(
    fixture: &ImageRouterFixture,
    request_id: &str,
    operation: &str,
    expected_amount_picos: i64,
    expected_quantity: i64,
    measure: &str,
) {
    fixture
        .assert_v21(request_id, operation, "SUCCESS", true)
        .await;
    let request =
        QueryV2Repository::get_request(fixture.app_state.database(), request_id.to_owned())
            .await
            .unwrap();
    assert_eq!(
        request.settlement_status.as_deref(),
        Some("SETTLED"),
        "{operation} request={request:?}"
    );
    assert_eq!(
        request.cost.known_source_amount_picos,
        Some(expected_amount_picos)
    );
    assert_eq!(request.cost.usd_amount_picos, Some(expected_amount_picos));
    let costs =
        QueryV2Repository::load_cost_components(fixture.app_state.database(), request.record_id)
            .await
            .unwrap();
    assert_eq!(costs.len(), 1);
    assert_eq!(costs[0].rating_status, "RATED");
    assert_eq!(costs[0].source_currency_code.as_deref(), Some("USD"));
    assert_eq!(costs[0].source_amount_picos, Some(expected_amount_picos));
    let quantities =
        QueryV2Repository::load_usage_quantities(fixture.app_state.database(), request.record_id)
            .await
            .unwrap();
    assert!(
        quantities.iter().any(|quantity| {
            quantity.component_ordinal == 1
                && quantity.measure == measure
                && quantity.accounting_role == "CHARGEABLE"
                && quantity
                    .quantity
                    .as_deref()
                    .map(|v| v.parse::<i64>().unwrap())
                    == Some(expected_quantity)
        }),
        "missing {measure}={expected_quantity}: {quantities:?}"
    );
}

#[tokio::test]
async fn siliconflow_all_scenes_share_one_exact_v17_cost_and_credit_chain_per_dispatch() {
    let upstream = MockUpstream::spawn_json_routes(vec![
        ("/v1/chat/completions", fixture_value("chat")),
        ("/v1/messages", fixture_value("messages")),
        ("/v1/embeddings", fixture_value("embeddings")),
        ("/v1/rerank", fixture_value("rerank")),
        ("/v1/images/generations", fixture_value("images")),
    ])
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-r108-siliconflow-billing.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        all_siliconflow_capabilities(),
    )
    .await;
    fixture
        .make_scenes_metered(&[
            (BillingScene::Conversation, TOKEN_INPUT_STANDARD, 2),
            (BillingScene::Embedding, TOKEN_INPUT_STANDARD, 3),
            (BillingScene::Rerank, TOKEN_INPUT_STANDARD, 4),
            (BillingScene::ImageGeneration, IMAGE_OUTPUT_FINAL, 5),
            (BillingScene::ImageEdit, IMAGE_OUTPUT_FINAL, 600_000_000_000),
        ])
        .await;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();

    let mut completed = Vec::new();
    for (path, body, operation, amount, quantity, measure) in [
        (
            "/openai/v1/chat/completions",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}]}),
            "CONVERSATION",
            20,
            10,
            "TOKEN",
        ),
        (
            "/anthropic/v1/messages",
            json!({"model":fixture.requested_model,"messages":[{"role":"user","content":"hi"}],"max_tokens":32}),
            "CONVERSATION",
            26,
            13,
            "TOKEN",
        ),
        (
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":["first","second"]}),
            "EMBEDDING",
            24,
            8,
            "TOKEN",
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":"gateway","documents":["first","second"]}),
            "RERANK",
            600,
            150,
            "TOKEN",
        ),
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw"}),
            "IMAGE_GENERATION",
            10,
            2,
            "IMAGE",
        ),
        (
            "/openai/v1/images/edits",
            json!({"model":fixture.requested_model,"prompt":"edit","images":[{"image_url":"https://example.test/reference.png"}]}),
            "IMAGE_EDIT",
            1_200_000_000_000,
            2,
            "IMAGE",
        ),
    ] {
        let (response, request_id) = fixture.post_json(path, body).await;
        let (status, response_body) = consume(response).await;
        assert_eq!(status, StatusCode::OK, "{path}: {response_body}");
        assert_rated_settlement(&fixture, &request_id, operation, amount, quantity, measure).await;
        completed.push((request_id, operation, amount, quantity, measure));
    }
    assert_eq!(upstream.requests().await.len(), 6);
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    let expected_total = completed.iter().map(|entry| entry.2).sum::<i64>();
    assert_eq!(expected_total, 1_200_000_000_680);
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - expected_total
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + expected_total
    );
    assert_eq!(after.projection.unknown_exposure_count, 0);
    assert!(
        after.projection.available_amount_picos < 0,
        "positive admission may settle to a truthful negative terminal balance"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn cliproxyapi_main_and_hosted_image_components_rate_and_debit_once() {
    let upstream = MockUpstream::spawn(json!({
        "id":"resp-billed",
        "object":"response",
        "created_at":1,
        "status":"completed",
        "model":"upstream-image-model",
        "output":[
            {"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"done"}]},
            {"type":"image_generation_call","id":"call-1","status":"completed","result":"SU1BR0U="}
        ],
        "usage":{"input_tokens":13,"input_tokens_details":{"cached_tokens":0},"output_tokens":5,"total_tokens":18},
        "tool_usage":{"image_gen":{"images":1,"image_tokens":240}}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r106-cliproxyapi-component-billing.sqlite",
        ChannelType::Cliproxyapi,
        &upstream.base_url,
        ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]),
    )
    .await;
    let tool_id = fixture
        .create_and_select_hosted_image_tool("billed-image-tool")
        .await;
    fixture
        .make_model_scenes_metered(
            fixture.physical_model_id,
            &[(BillingScene::Conversation, TOKEN_INPUT_STANDARD, 2)],
        )
        .await;
    fixture
        .make_model_scenes_metered(
            tool_id,
            &[(BillingScene::HostedImageTool, IMAGE_OUTPUT_FINAL, 7)],
        )
        .await;
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();

    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/responses",
            json!({
                "model":fixture.requested_model,
                "input":"draw",
                "tools":[{"type":"image_generation","quality":"high","size":"1024x1024"}]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v21(&request_id, "CONVERSATION", "SUCCESS", true)
        .await;
    let request = QueryV2Repository::get_request(fixture.app_state.database(), request_id.clone())
        .await
        .unwrap();
    let mut costs =
        QueryV2Repository::load_cost_components(fixture.app_state.database(), request.record_id)
            .await
            .unwrap();
    costs.sort_by_key(|component| component.component_ordinal);
    assert_eq!(
        request.settlement_status.as_deref(),
        Some("SETTLED"),
        "request={request:?} costs={costs:?}"
    );
    assert_eq!(request.cost.known_source_amount_picos, Some(33));
    assert_eq!(costs.len(), 2);
    assert_eq!(costs[0].model_id, fixture.physical_model_id);
    assert_eq!(costs[0].source_amount_picos, Some(26));
    assert_eq!(costs[1].model_id, tool_id);
    assert_eq!(costs[1].source_amount_picos, Some(7));
    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 33
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + 33
    );
    assert_eq!(after.projection.unknown_exposure_count, 0);

    upstream.stop().await;
    fixture.close().await;
}
