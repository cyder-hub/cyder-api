use super::*;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";

#[tokio::test]
async fn xai_native_image_response_preserves_output_token_partitions() {
    let upstream = MockUpstream::spawn(json!({
        "data":[{"b64_json":PNG,"mime_type":null}],
        "usage":{"output_tokens":40,"output_tokens_details":{
            "text_tokens":10,"reasoning_tokens":5,"image_tokens":25
        }}
    }))
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-xai-native-image-usage.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw"}),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"][0]["b64_json"], PNG);
    fixture
        .assert_v23(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let record = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    let quantities = record.billing.usage.clone();
    let quantity = |modality: &str, purpose: &str, role: Option<&str>| {
        quantities
            .iter()
            .find(|row| {
                serde_json::to_value(row.measure).unwrap() == "TOKEN"
                    && serde_json::to_value(row.direction).unwrap() == "OUTPUT"
                    && serde_json::to_value(row.modality).unwrap() == modality
                    && serde_json::to_value(row.purpose).unwrap() == purpose
                    && serde_json::to_value(row.accounting_role).unwrap()
                        == serde_json::to_value(role).unwrap()
            })
            .and_then(|row| row.quantity.map(|n| n.get()))
    };
    assert_eq!(quantity("IMAGE", "STANDARD", Some("CHARGEABLE")), Some(25));
    assert_eq!(quantity("TEXT", "STANDARD", Some("CHARGEABLE")), Some(15));
    assert_eq!(quantity("TEXT", "REASONING", Some("DETAIL")), Some(5));
    assert_eq!(quantity("ALL", "PROVIDER_TOTAL", None), Some(40));
    assert_eq!(record.summary.data.known_output_tokens, Some(40));
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_generation_uses_one_json_dispatch_and_actual_result_count() {
    let fixture_json: Value = serde_json::from_slice(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/transform/src/transform/testdata/r105_r109/xai-images-response.json"
    )))
    .unwrap();
    let upstream = MockUpstream::spawn(fixture_json["response"].clone()).await;
    let fixture = ImageRouterFixture::new(
        "r10509-xai-image-generation.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model":fixture.requested_model,"prompt":"draw a skyline","n":3,
                "size":"auto","aspect_ratio":"21:9","resolution":"2k",
                "quality":"medium","response_format":"b64_json"
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    assert_eq!(
        body["data"][0]["url"],
        fixture_json["response"]["data"][0]["url"]
    );
    assert_eq!(body["data"][1]["b64_json"], PNG);
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].path, "/v1/images/generations");
    assert_eq!(
        captured[0].headers.get(CONTENT_TYPE).unwrap(),
        "application/json"
    );
    assert_eq!(
        captured[0].headers.get("authorization").unwrap(),
        "Bearer r102-image-provider-secret"
    );
    let wire: Value = serde_json::from_slice(&captured[0].body).unwrap();
    assert_eq!(wire["model"], "upstream-image-model");
    assert_eq!(wire["n"], 3);
    assert_eq!(wire["aspect_ratio"], "21:9");
    assert_eq!(wire["resolution"], "2k");
    assert_eq!(wire["quality"], "medium");
    assert_eq!(wire["response_format"], "b64_json");
    assert!(wire.get("size").is_none());
    fixture
        .assert_v23(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = cyder_database::query_v2::v22::RequestQueryRepositoryV22::get_detail(
        fixture.database(),
        request_id,
    )
    .await
    .unwrap();
    let results = record.billing.images.clone();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|result| {
        result
            .spec
            .as_ref()
            .and_then(|spec| spec.dimensions.as_ref())
            .is_none()
    }));
    // Four-state valuation retains request facts even without wallet charging.
    // The requested tier remains declared, never confirmed output evidence.
    assert_eq!(
        results[0]
            .spec
            .as_ref()
            .and_then(|spec| spec.resolution.as_ref())
            .map(|label| label.value.as_str()),
        Some("2k")
    );
    assert_eq!(
        results[0]
            .spec
            .as_ref()
            .and_then(|spec| spec.resolution.as_ref())
            .map(|label| label.source),
        Some(cyder_domain::usage::v2::ImageSpecSource::RequestDeclared)
    );
    assert_ne!(record.summary.data.pricing_amount_picos, Some(1250));
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_edit_preserves_single_and_multiple_reference_order() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example/edit.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-xai-image-edit.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture.post_json("/openai/v1/images/edits",json!({
        "model":fixture.requested_model,"prompt":"edit one","image":"https://example.invalid/one.png",
        "n":10,"aspect_ratio":"auto"
    })).await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v23(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    let (response, _) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model":fixture.requested_model,"prompt":"edit two",
                "image":["https://example.invalid/one.png",format!("data:image/png;base64,{PNG}")],
                "n":2,"aspect_ratio":"16:9"
            }),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 2);
    let single: Value = serde_json::from_slice(&captured[0].body).unwrap();
    assert_eq!(single["image"]["url"], "https://example.invalid/one.png");
    assert!(single.get("images").is_none() && single.get("aspect_ratio").is_none());
    let multiple: Value = serde_json::from_slice(&captured[1].body).unwrap();
    assert!(multiple.get("image").is_none());
    assert_eq!(
        multiple["images"][0]["url"],
        "https://example.invalid/one.png"
    );
    assert_eq!(
        multiple["images"][1]["url"],
        format!("data:image/png;base64,{PNG}")
    );
    assert_eq!(multiple["aspect_ratio"], "16:9");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_multipart_edit_encodes_local_bytes_without_extra_http() {
    use base64::Engine as _;
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://images.example/edit.png"}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-xai-image-multipart.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    let boundary = "xai-image-boundary";
    let mut body = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nedit\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"input.png\"\r\nContent-Type: image/png\r\n\r\n",fixture.requested_model).into_bytes();
    body.extend_from_slice(&png);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let (response, _) = fixture
        .post(
            "/openai/v1/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            body,
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 1);
    assert_eq!(
        captured[0].headers.get(CONTENT_TYPE).unwrap(),
        "application/json"
    );
    let wire: Value = serde_json::from_slice(&captured[0].body).unwrap();
    assert_eq!(wire["image"]["url"], format!("data:image/png;base64,{PNG}"));
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_xai_invalid_inputs_dispatch_zero_times() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-xai-image-reject.sqlite",
        ChannelType::Xai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    for (path, additional) in [
        ("/openai/v1/images/generations", json!({"n":11})),
        ("/openai/v1/images/generations", json!({"n":0})),
        ("/openai/v1/images/generations", json!({"size":"1024x1024"})),
        ("/openai/v1/images/generations", json!({"quality":"hd"})),
        (
            "/openai/v1/images/generations",
            json!({"aspect_ratio":"7:8"}),
        ),
        ("/openai/v1/images/generations", json!({"resolution":"4k"})),
        (
            "/openai/v1/images/generations",
            json!({"response_format":"foo"}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"output_format":"png"}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"background":"transparent"}),
        ),
        ("/openai/v1/images/generations", json!({"stream":true})),
        (
            "/openai/v1/images/generations",
            json!({"storage_options":{}}),
        ),
        ("/openai/v1/images/edits", json!({"image":"file-1"})),
        (
            "/openai/v1/images/edits",
            json!({"image":"https://example.invalid/a.png","aspect_ratio":"1:1"}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"image":"https://example.invalid/a.png","mask":"https://example.invalid/mask.png"}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"image":vec!["https://example.invalid/a.png";6]}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"image":"data:image/png;base64,AA=="}),
        ),
    ] {
        let mut body = json!({"model":fixture.requested_model,"prompt":"draw"});
        body.as_object_mut()
            .unwrap()
            .extend(additional.as_object().unwrap().clone());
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
async fn r105_r109_xai_unusable_terminal_result_fails_after_one_dispatch() {
    for (name, response) in [
        ("empty", json!({"created":1,"data":[]})),
        (
            "partial",
            json!({"created":1,"data":[{"url":"https://example.invalid/a.png"},{}]}),
        ),
        (
            "bad-url",
            json!({"created":1,"data":[{"url":"file:///secret.png"}]}),
        ),
        (
            "bad-base64",
            json!({"created":1,"data":[{"b64_json":"AA=="}]}),
        ),
        (
            "wrong-mime",
            json!({"created":1,"data":[{"b64_json":PNG,"media_type":"image/jpeg"}]}),
        ),
        ("task", json!({"id":"task-1","status":"processing"})),
    ] {
        let upstream = MockUpstream::spawn(response).await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-xai-image-{name}.sqlite"),
            ChannelType::Xai,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"draw","n":2}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(upstream.requests().await.len(), 1);
        fixture
            .assert_v23(&request_id, "IMAGE_GENERATION", "ERROR", true)
            .await;
        upstream.stop().await;
        fixture.close().await;
    }
}
