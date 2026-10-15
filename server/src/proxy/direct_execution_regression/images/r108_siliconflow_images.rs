use super::*;

#[tokio::test]
async fn siliconflow_generation_maps_native_fields_and_projects_url_response() {
    let response: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r106_r108/siliconflow-images-response.json"
    )))
    .unwrap();
    let upstream = MockUpstream::spawn(response).await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-image-generation.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let before = chrono::Utc::now().timestamp();
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model":fixture.requested_model,
                "prompt":"draw a stable gateway",
                "n":1,
                "size":"1024x1024",
                "stream":false,
                "seed":7,
                "negative_prompt":"blur",
                "num_inference_steps":25,
                "guidance_scale":7.5,
                "cfg":4.0,
                "response_format":"url"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["created"]
            .as_i64()
            .is_some_and(|created| created >= before)
    );
    assert_eq!(
        body["data"][0]["url"],
        "https://images.invalid/synthetic-sf-one.png"
    );
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/generations");
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["prompt"], "draw a stable gateway");
    assert_eq!(wire["image_size"], "1024x1024");
    assert_eq!(wire["seed"], 7);
    assert_eq!(wire["negative_prompt"], "blur");
    assert_eq!(wire["num_inference_steps"], 25);
    assert_eq!(wire["guidance_scale"], 7.5);
    assert_eq!(wire["cfg"], 4.0);
    for absent in ["n", "size", "stream", "response_format", "batch_size"] {
        assert!(wire.get(absent).is_none(), "{absent}: {wire}");
    }
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_edit_uses_generation_endpoint_and_three_ordered_references() {
    let upstream = MockUpstream::spawn(json!({
        "images":[{"url":"https://images.example/edited.png"}]
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-image-edit.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model":fixture.requested_model,
                "prompt":"edit",
                "images":[
                    {"image_url":"https://example.test/one.png"},
                    {"image_url":"data:image/png;base64,QUE="},
                    {"image_url":"https://example.test/three.png"}
                ]
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["url"], "https://images.example/edited.png");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/generations");
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["image"], "https://example.test/one.png");
    assert_eq!(wire["image2"], "data:image/png;base64,QUE=");
    assert_eq!(wire["image3"], "https://example.test/three.png");

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_multipart_edit_materializes_local_bytes_as_bounded_data_url() {
    let upstream = MockUpstream::spawn(json!({
        "images":[{"url":"https://images.example/multipart.png"}]
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-image-multipart.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let boundary = "sf-router-boundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nedit\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"input.png\"\r\nContent-Type: image/png\r\n\r\nPNG\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"cfg\"\r\n\r\n4.0\r\n--{boundary}--\r\n",
        fixture.requested_model
    );
    let (response, _) = fixture
        .post(
            "/openai/v1/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            body.into_bytes(),
        )
        .await;
    let (status, projected) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{projected}");
    let requests = upstream.requests().await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/v1/images/generations");
    assert_eq!(
        requests[0].headers.get(CONTENT_TYPE).unwrap(),
        "application/json"
    );
    let wire: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(wire["image"], "data:image/png;base64,UE5H");
    assert_eq!(wire["cfg"], 4.0);

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_unsupported_image_inputs_dispatch_zero_times() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new(
        "r108-siliconflow-image-reject.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    for (path, body) in [
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"p","n":2}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"p","batch_size":1}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"p","stream":true}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"p","quality":"hd"}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"p","response_format":"b64_json"}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"model":fixture.requested_model,"prompt":"p","images":[{"file_id":"file-1"}]}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"model":fixture.requested_model,"prompt":"p","images":[{"image_url":"https://example.test/i.png"}],"mask":{"image_url":"https://example.test/m.png"}}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"model":fixture.requested_model,"prompt":"p","images":["https://example.test/1","https://example.test/2","https://example.test/3","https://example.test/4"]}),
        ),
    ] {
        let (response, _) = fixture.post_json(path, body).await;
        assert!(
            response.status().is_client_error(),
            "{path}: {}",
            response.status()
        );
    }
    assert!(upstream.requests().await.is_empty());

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_post_patch_operation_validation_prevents_reference_injection() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let mut fixture = ImageRouterFixture::new(
        "r108-siliconflow-image-patch.sqlite",
        ChannelType::Siliconflow,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture
        .app_state
        .admin()
        .request_patch
        .create_variant(
            fixture.provider_id,
            None,
            RequestPatchVariantInput {
                provider_id: fixture.provider_id,
                request_contract: cyder_domain::channel::ApiRequestContractId::SiliconflowImages,
                model_id: None,
                suffix: Some("inject-image".into()),
                enabled: true,
                expose_in_models: true,
                rules: vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: "/image2".into(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!("https://example.test/injected.png"))),
                    description: Some("must fail generation operation revalidation".into()),
                }],
            },
        )
        .await
        .unwrap();
    fixture.app_state.catalog().clear_cache().await;
    fixture.app_state.catalog().reload().await;
    fixture.requested_model.push_str("-inject-image");
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw"}),
        )
        .await;
    assert!(response.status().is_client_error());
    assert!(upstream.requests().await.is_empty());

    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn siliconflow_empty_or_invalid_image_results_fail_after_one_dispatch() {
    for (name, upstream_body) in [
        ("empty", json!({"images":[]})),
        (
            "invalid-uri",
            json!({"images":[{"url":"file:///private.png"}]}),
        ),
    ] {
        let upstream = MockUpstream::spawn(upstream_body).await;
        let fixture = ImageRouterFixture::new(
            &format!("r108-siliconflow-image-response-{name}.sqlite"),
            ChannelType::Siliconflow,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, _) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"draw"}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.stop().await;
        fixture.close().await;
    }
}
