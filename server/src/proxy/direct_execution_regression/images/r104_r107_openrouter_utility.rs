//! R10.4 OpenRouter Utility regression: Embeddings and Rerank.
//!
//! These tests enter through the public OpenAI surface, use the current
//! authentication/catalog path, dispatch to a loopback mock at the platform's
//! own `/api/v1/...` root, and then read the persisted V22 unified usage facts. They
//! never contact a real provider and they never discover capability upstream.

use super::*;

fn utility_capabilities() -> ModelCapabilitySet {
    ModelCapabilitySet::from_array([ModelCapability::Embedding, ModelCapability::Rerank])
}

fn openrouter_utility_fixture(name: &str) -> Value {
    let bytes: &[u8] = match name {
        "embeddings" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-embeddings-response.json"
        ))
        .as_slice(),
        "embeddings-base64" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-embeddings-base64-response.json"
        ))
        .as_slice(),
        "rerank" => include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../crates/transform/src/transform/testdata/r104_r107/openrouter-rerank-response.json"
        ))
        .as_slice(),
        other => panic!("unknown OpenRouter utility fixture {other}"),
    };
    serde_json::from_slice(bytes).unwrap()
}

async fn openrouter_utility_fixture_for(
    name: &str,
    routes: Vec<(&'static str, Value)>,
) -> (MockUpstream, ImageRouterFixture) {
    let upstream = MockUpstream::spawn_json_routes(routes).await;
    let fixture = ImageRouterFixture::new(
        name,
        ChannelType::Openrouter,
        &upstream.base_url,
        utility_capabilities(),
    )
    .await;
    (upstream, fixture)
}

async fn persisted_quantity(
    fixture: &ImageRouterFixture,
    request_id: &str,
    direction: &str,
    cache_kind: &str,
    purpose: &str,
) -> Option<i64> {
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.to_owned(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    quantities
        .iter()
        .filter(|row| {
            serde_json::to_value(row.direction).unwrap() == direction
                && serde_json::to_value(row.cache_kind).unwrap() == cache_kind
                && serde_json::to_value(row.purpose).unwrap() == purpose
        })
        .map(|row| row.quantity.map(|n| n.get()))
        .next()
        .flatten()
}

#[tokio::test]
async fn r104_r107_openrouter_embeddings_dispatch_the_text_contract_through_logical_acl() {
    let (upstream, mut fixture) = openrouter_utility_fixture_for(
        "r104-openrouter-embeddings.sqlite",
        vec![(
            "/api/v1/embeddings",
            openrouter_utility_fixture("embeddings"),
        )],
    )
    .await;
    // The operator reaches the model through its public Logical name only.
    let direct_name = fixture.requested_model.clone();
    let logical_id = fixture
        .create_follow_target_logical("openrouter-embedding-logical")
        .await;
    fixture.allow_only_logical(logical_id).await;

    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({
                "model": fixture.requested_model,
                "input": ["first", "second"],
                "encoding_format": "float",
                "dimensions": 256,
                "input_type": "search_query",
                "user": "operator-1"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The platform vectors are relayed verbatim; the gateway never re-encodes
    // or reinterprets them.
    assert_eq!(body["data"][0]["index"], 0);
    assert_eq!(
        body["data"][0]["embedding"],
        json!([0.0023064255, -0.009327292, 0.015797347])
    );
    // The platform's own monetary `cost` stays visible but is not a token.
    assert_eq!(body["usage"]["cost"], 0.000004);

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/v1/embeddings");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["input"], json!(["first", "second"]));
    assert_eq!(wire["encoding_format"], "float");
    assert_eq!(wire["dimensions"], 256);
    assert_eq!(wire["input_type"], "search_query");
    assert_eq!(wire["user"], "operator-1");

    fixture
        .assert_v24(&request_id, "EMBEDDING", "SUCCESS", true)
        .await;
    // `prompt_tokens`/`total_tokens` are the declared token contract.
    assert_eq!(
        persisted_quantity(&fixture, &request_id, "INPUT", "UNCACHED", "STANDARD").await,
        Some(16)
    );
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    assert!(
        quantities
            .iter()
            .all(|row| row.quantity.map(|n| n.get()) != Some(4)
                && row.quantity.map(|n| n.get()) != Some(4000)),
        "the platform cost must never become a token quantity: {quantities:?}"
    );

    // A model outside the key's ACL is refused before dispatch.
    let (denied, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model": direct_name, "input": "denied"}),
        )
        .await;
    assert_eq!(denied.status(), StatusCode::BAD_REQUEST);
    assert_eq!(upstream.requests().await.len(), 1);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_embeddings_keep_a_base64_vector_verbatim() {
    let (upstream, fixture) = openrouter_utility_fixture_for(
        "r104-openrouter-embeddings-base64.sqlite",
        vec![(
            "/api/v1/embeddings",
            openrouter_utility_fixture("embeddings-base64"),
        )],
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({
                "model": fixture.requested_model,
                "input": "one fragment",
                "encoding_format": "base64"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["embedding"], "AAECAwQFBgcICQoLDA0ODw==");

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["encoding_format"], "base64");

    fixture
        .assert_v24(&request_id, "EMBEDDING", "SUCCESS", true)
        .await;
    assert_eq!(
        persisted_quantity(&fixture, &request_id, "INPUT", "UNCACHED", "STANDARD").await,
        Some(8)
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_rerank_meters_declared_tokens_and_never_search_units() {
    let (upstream, fixture) = openrouter_utility_fixture_for(
        "r104-openrouter-rerank.sqlite",
        vec![("/api/v1/rerank", openrouter_utility_fixture("rerank"))],
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({
                "model": fixture.requested_model,
                "query": "gateway",
                "documents": ["first", "second"],
                "top_n": 2,
                "return_documents": true
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Platform ordering and returned documents cross unchanged.
    assert_eq!(body["results"][0]["index"], 2);
    assert_eq!(body["results"][0]["relevance_score"], 0.98);
    assert_eq!(
        body["results"][0]["document"]["text"],
        "Synthetic document two."
    );
    assert_eq!(body["usage"]["search_units"], 1);

    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/v1/rerank");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["query"], "gateway");
    assert_eq!(wire["documents"], json!(["first", "second"]));
    assert_eq!(wire["top_n"], 2);
    assert_eq!(wire["return_documents"], true);
    // No field the OpenRouter text contract does not declare crosses.
    assert!(wire.get("instruction").is_none(), "{wire}");
    assert!(wire.get("max_chunks_per_doc").is_none(), "{wire}");
    assert!(wire.get("overlap_tokens").is_none(), "{wire}");

    fixture
        .assert_v24(&request_id, "RERANK", "SUCCESS", true)
        .await;
    // `total_tokens` is the only declared token meter; `search_units` is the
    // platform's own billing unit and can never become a token quantity.
    assert_eq!(
        persisted_quantity(&fixture, &request_id, "INPUT", "UNCACHED", "STANDARD").await,
        Some(150)
    );
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    assert!(
        quantities
            .iter()
            .all(|row| row.quantity.map(|n| n.get()) != Some(1)),
        "search_units must never be metered as a token: {quantities:?}"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_rerank_without_declared_tokens_stays_unknown() {
    let (upstream, fixture) = openrouter_utility_fixture_for(
        "r104-openrouter-rerank-unknown.sqlite",
        vec![(
            "/api/v1/rerank",
            json!({
                "id": "gen-rerank-unknown",
                "model": "upstream-image-model",
                "results": [{"index": 0, "relevance_score": 0.5}],
                "usage": {"search_units": 3, "cost": 0.0005}
            }),
        )],
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({
                "model": fixture.requested_model,
                "query": "gateway",
                "documents": ["first"]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    fixture
        .assert_v24(&request_id, "RERANK", "SUCCESS", true)
        .await;
    // A platform answer that declares only `search_units` keeps the token
    // quantity unknown instead of inventing a zero.
    assert_eq!(
        persisted_quantity(&fixture, &request_id, "INPUT", "UNCACHED", "STANDARD").await,
        None
    );
    let record = cyder_database::query_v2::v24::RequestQueryRepositoryV24::get_detail(
        fixture.database(),
        request_id.clone(),
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    assert!(
        quantities
            .iter()
            .all(|row| row.quantity.map(|n| n.get()) != Some(0)),
        "a missing token count must never be recorded as zero: {quantities:?}"
    );
    assert!(
        quantities.iter().any(
            |q| q.measure == cyder_domain::usage::v2::UsageMeasure::Token
                && q.direction == cyder_domain::usage::v2::UsageDirection::Input
                && q.quantity.is_none()
                && q.unknown_reason.is_some()
        ),
        "missing token quantity must have its actual unknown reason"
    );
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("unknown rerank statistics password")
        .await
        .unwrap();
    let statistics = super::accounting::manager_usage(
        &fixture,
        &tokens.access_token,
        record.summary.record.received_at - 1,
        chrono::Utc::now().timestamp_millis() + 1,
        "VALUATION",
        json!({}),
    )
    .await;
    assert_eq!(statistics["current"]["summary"]["requests"]["total"], "1");
    assert_eq!(
        statistics["current"]["summary"]["usage"]["uncached_input"]["known_sum"],
        "0"
    );
    assert_eq!(
        statistics["current"]["summary"]["usage"]["uncached_input"]["unknown_samples"],
        "1"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_invalid_utility_inputs_dispatch_zero_times() {
    let (upstream, fixture) = openrouter_utility_fixture_for(
        "r104-openrouter-utility-refusal.sqlite",
        vec![("/api/v1/rerank", openrouter_utility_fixture("rerank"))],
    )
    .await;
    for (path, operation, body) in [
        // Multimodal and streaming embedding inputs are outside the declared
        // OpenRouter text/token contract.
        (
            "/openai/v1/embeddings",
            "EMBEDDING",
            json!({"model":fixture.requested_model,"input":[{"content":[{"type":"text","text":"x"}]}]}),
        ),
        (
            "/openai/v1/embeddings",
            "EMBEDDING",
            json!({"model":fixture.requested_model,"input":"text","stream":true}),
        ),
        (
            "/openai/v1/embeddings",
            "EMBEDDING",
            json!({"model":fixture.requested_model,"input":"text","provider":{"only":["p"]}}),
        ),
        (
            "/openai/v1/embeddings",
            "EMBEDDING",
            json!({"model":fixture.requested_model,"input":"text","encoding_format":"int8"}),
        ),
        // Rerank is text-only: object documents, instruction and streaming are
        // never forwarded.
        (
            "/openai/v1/rerank",
            "RERANK",
            json!({"model":fixture.requested_model,"query":"q","documents":[{"text":"object"}]}),
        ),
        (
            "/openai/v1/rerank",
            "RERANK",
            json!({"model":fixture.requested_model,"query":"q","documents":["one"],"instruction":"rank"}),
        ),
        (
            "/openai/v1/rerank",
            "RERANK",
            json!({"model":fixture.requested_model,"query":"q","documents":["one"],"stream":true}),
        ),
    ] {
        let (response, request_id) = fixture.post_json(path, body.clone()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}: {body}");
        fixture
            .assert_v24(&request_id, operation, "ERROR", false)
            .await;
    }
    assert!(
        upstream.requests().await.is_empty(),
        "a refused utility request must never reach the upstream"
    );

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r104_r107_openrouter_utility_requires_the_declared_model_operation() {
    let upstream = MockUpstream::spawn_json_routes(vec![(
        "/api/v1/rerank",
        openrouter_utility_fixture("rerank"),
    )])
    .await;
    let fixture = ImageRouterFixture::new(
        "r104-openrouter-utility-capability.sqlite",
        ChannelType::Openrouter,
        &upstream.base_url,
        ModelCapabilitySet::from_array([ModelCapability::Rerank]),
    )
    .await;
    // The model does not declare Embedding, so the request is refused before
    // any upstream call.
    let (refused, _) = fixture
        .post_json(
            "/openai/v1/embeddings",
            json!({"model": fixture.requested_model, "input": "hello"}),
        )
        .await;
    assert!(!refused.status().is_success());
    assert!(upstream.requests().await.is_empty());

    // The declared operation still works exactly once.
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/rerank",
            json!({"model": fixture.requested_model, "query": "q", "documents": ["one"]}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v24(&request_id, "RERANK", "SUCCESS", true)
        .await;

    upstream.stop().await;
    fixture.close().await;
}
