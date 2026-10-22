use super::*;

fn utility_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::Embedding, ModelCapability::Rerank])
}

async fn persisted_token_input(fixture: &ImageRouterFixture, request_id: &str) -> Option<i64> {
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_detail(
        fixture.database(),
        request_id.to_owned(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    quantities
        .iter()
        .find(|row| {
            serde_json::to_value(row.direction).unwrap() == "INPUT"
                && serde_json::to_value(row.cache_kind).unwrap() == "UNCACHED"
                && serde_json::to_value(row.purpose).unwrap() == "STANDARD"
        })
        .and_then(|row| row.quantity.map(|n| n.get()))
}

#[tokio::test]
async fn r105_r109_newapi_embedding_preserves_out_of_order_indices_and_logical_acl() {
    let response = json!({
        "object":"list","data":[
            {"object":"embedding","index":1,"embedding":[0.3,0.4]},
            {"object":"embedding","index":0,"embedding":[0.1,0.2]}
        ],"usage":{"prompt_tokens":4,"total_tokens":4}
    });
    let upstream = MockUpstream::spawn(response).await;
    let mut fixture = ImageRouterFixture::new(
        "r10509-newapi-embedding.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let direct_name = fixture.requested_model.clone();
    let logical_id = fixture
        .create_follow_target_logical("newapi-embedding-logical")
        .await;
    fixture.allow_only_logical(logical_id).await;
    let (response, request_id) = fixture.post_json("/openai/v1/embeddings", json!({
        "model":fixture.requested_model,"input":["first","second"],"dimensions":2,"encoding_format":"float"
    })).await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["index"], 1);
    assert_eq!(body["data"][1]["index"], 0);
    assert_eq!(body["data"][0]["embedding"], json!([0.3, 0.4]));
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/embeddings");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["input"], json!(["first", "second"]));
    assert_eq!(wire["dimensions"], 2);
    assert_eq!(wire["encoding_format"], "float");
    fixture
        .assert_v22(&request_id, "EMBEDDING", "SUCCESS", true)
        .await;
    assert_eq!(persisted_token_input(&fixture, &request_id).await, Some(4));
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
async fn r105_r109_newapi_rerank_keeps_false_and_native_chunk_fields_without_guessing_tokens() {
    let upstream =
        MockUpstream::spawn(json!({"results":[{"index":1,"relevance_score":0.8}],"usage":{}}))
            .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-rerank.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({
                "model":fixture.requested_model,"query":"query","documents":["first","second"],
                "top_n":1,"return_documents":false,"max_chunk_per_doc":0,"overlap_tokens":1000
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["results"][0]["index"], 1);
    assert!(body["results"][0].get("document").is_none());
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/rerank");
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["return_documents"], false);
    assert_eq!(wire["max_chunk_per_doc"], 0);
    assert_eq!(wire["overlap_tokens"], 1000);
    assert!(wire.get("max_chunks_per_doc").is_none());
    assert_eq!(
        wire["documents"][body["results"][0]["index"].as_u64().unwrap() as usize],
        "second"
    );
    fixture
        .assert_v22(&request_id, "RERANK", "SUCCESS", true)
        .await;
    assert_eq!(persisted_token_input(&fixture, &request_id).await, None);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_invalid_text_utility_inputs_dispatch_zero_times() {
    let upstream = MockUpstream::spawn(json!({"unexpected":true})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-utility-reject.sqlite",
        ChannelType::NewApi,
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
            json!({"model":fixture.requested_model,"input":"text","dimensions":0}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":"query","documents":[{"text":"image"}]}),
        ),
        (
            "/openai/v1/rerank",
            json!({"model":fixture.requested_model,"query":"query","documents":["one"],"max_chunks_per_doc":1}),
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
async fn r105_r109_newapi_malformed_embedding_result_fails_after_one_dispatch() {
    let upstream = MockUpstream::spawn(json!({"data":[{"index":0,"embedding":[0.1]},{"index":0,"embedding":[0.2]}],"usage":{"prompt_tokens":2,"total_tokens":2}})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-embedding-malformed.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model":fixture.requested_model,"input":["one","two"]}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}
