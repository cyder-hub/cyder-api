use super::*;

fn utility_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::Embedding, ModelCapability::Rerank])
}

#[tokio::test]
async fn siliconflow_embedding_dispatches_text_contract_through_logical_acl() {
    let response: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/cliproxy_siliconflow_sources/siliconflow-embeddings-response.json"
    )))
    .unwrap();
    let upstream = MockUpstream::spawn(response).await;
    let mut fixture = ImageRouterFixture::new(
        "siliconflow-embedding.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let direct_name = fixture.requested_model.clone();
    let logical_id = fixture
        .create_follow_target_logical("siliconflow-embedding-logical")
        .await;
    fixture.allow_only_logical(logical_id).await;

    let (response, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({
                "model":fixture.requested_model,
                "input":["first","second"],
                "encoding_format":"float",
                "dimensions":256
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["index"], 0);
    assert!(body["data"][0]["embedding"].is_array());

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/embeddings");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["input"], json!(["first", "second"]));
    assert_eq!(wire["encoding_format"], "float");
    assert_eq!(wire["dimensions"], 256);

    let (denied, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model":direct_name,"input":"denied"}),
        )
        .await;
    assert_eq!(denied.status(), StatusCode::BAD_REQUEST);
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_rerank_dispatches_declared_text_controls_and_preserves_metadata() {
    let response: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/cliproxy_siliconflow_sources/siliconflow-rerank-response.json"
    )))
    .unwrap();
    let upstream = MockUpstream::spawn(response).await;
    let fixture = ImageRouterFixture::new(
        "siliconflow-rerank.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({
                "model":fixture.requested_model,
                "query":"gateway",
                "documents":["first","second"],
                "instruction":"rank by relevance",
                "top_n":2,
                "return_documents":true,
                "max_chunks_per_doc":1024,
                "overlap_tokens":80
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["results"][0]["index"], 1);
    assert_eq!(body["results"][0]["document"]["text"], "second");
    assert_eq!(body["meta"]["billed_units"]["search_units"], 1);

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/rerank");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["query"], "gateway");
    assert_eq!(wire["documents"], json!(["first", "second"]));
    assert_eq!(wire["instruction"], "rank by relevance");
    assert_eq!(wire["top_n"], 2);
    assert_eq!(wire["return_documents"], true);
    assert_eq!(wire["max_chunks_per_doc"], 1024);
    assert_eq!(wire["overlap_tokens"], 80);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_invalid_or_streaming_utility_inputs_dispatch_zero_times() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new(
        "siliconflow-utility-reject.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    for (path, body) in [
        (
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":[1,2]}),
        ),
        (
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":{"image":"data:image/png;base64,AA=="}}),
        ),
        (
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":"text","stream":true}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":"q","documents":[{"text":"object"}]}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":{"image":"url"},"documents":["one"]}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":"q","documents":["one"],"stream":true}),
        ),
    ] {
        let (response, _) = fixture.post_json(path, body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    assert!(upstream.requests().await.is_empty());

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_malformed_utility_response_fails_after_one_dispatch() {
    let upstream = MockUpstream::spawn(json!({
        "data":[{"index":0,"embedding":[]}],
        "usage":{"prompt_tokens":1,"total_tokens":1}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "siliconflow-utility-response-reject.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":"hello"}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}
