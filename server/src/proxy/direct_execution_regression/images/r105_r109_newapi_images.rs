use super::*;

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=";

#[tokio::test]
async fn r105_r109_newapi_images_json_generation_and_edit_preserve_public_fields() {
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"url":"https://example.invalid/a.png","b64_json":""},{"url":"","b64_json":PNG}]}),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-json.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({
                "model":fixture.requested_model,"prompt":"draw","n":128,"stream":false,
                "size":"1024x1024","quality":"high","output_format":"png",
                "background":"transparent","response_format":"url","partial_images":0,
                "watermark":false,"output_compression":0,"extra_fields":{"seed":0}
            }),
        )
        .await;
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"].as_array().unwrap().len(), 2);
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/edits",
            json!({
                "model":fixture.requested_model,"prompt":"edit","image":[
                    "https://example.invalid/a.png", format!("data:image/png;base64,{PNG}")
                ],"mask":"https://example.invalid/mask.png","input_fidelity":"high",
                "stream":false
            }),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v17(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 2);
    assert!(
        captured
            .iter()
            .all(|request| request.headers[CONTENT_TYPE] == "application/json")
    );
    let generation: Value = serde_json::from_slice(&captured[0].body).unwrap();
    assert_eq!(generation["model"], "upstream-image-model");
    assert_eq!(generation["n"], 128);
    assert_eq!(generation["stream"], false);
    assert_eq!(generation["partial_images"], 0);
    assert_eq!(generation["watermark"], false);
    assert_eq!(generation["output_compression"], 0);
    assert_eq!(generation["extra_fields"]["seed"], 0);
    let edit: Value = serde_json::from_slice(&captured[1].body).unwrap();
    assert_eq!(captured[1].path, "/v1/images/edits");
    assert_eq!(edit["image"][0], "https://example.invalid/a.png");
    assert_eq!(edit["image"][1], format!("data:image/png;base64,{PNG}"));
    assert_eq!(edit["mask"], "https://example.invalid/mask.png");
    assert_eq!(edit["input_fidelity"], "high");
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_images_multipart_keeps_bytes_mask_and_false_zero_fields() {
    use base64::Engine as _;
    let upstream =
        MockUpstream::spawn(json!({"created":1,"data":[{"url":"https://example.invalid/a.png"}]}))
            .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-multipart.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let boundary = "newapi-images-test";
    let png = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap();
    let mut body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"prompt\"\r\n\r\nedit\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"one.png\"\r\nContent-Type: image/png\r\n\r\n",
        fixture.requested_model
    ).into_bytes();
    body.extend_from_slice(&png);
    body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"mask\"; filename=\"mask.png\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
    body.extend_from_slice(&png);
    body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"stream\"\r\n\r\nfalse\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"watermark\"\r\n\r\nfalse\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"partial_images\"\r\n\r\n0\r\n--{boundary}--\r\n").as_bytes());
    let (response, request_id) = fixture
        .post(
            "/openai/v1/images/edits",
            &format!("multipart/form-data; boundary={boundary}"),
            body,
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v17(&request_id, "IMAGE_EDIT", "SUCCESS", true)
        .await;
    let captured = upstream.requests().await;
    assert_eq!(captured.len(), 1);
    assert!(
        captured[0].headers[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    let wire = String::from_utf8_lossy(&captured[0].body);
    assert_eq!(
        captured[0]
            .body
            .windows(png.len())
            .filter(|window| *window == png.as_slice())
            .count(),
        2
    );
    for expected in [
        "upstream-image-model",
        "name=\"watermark\"\r\n\r\nfalse",
        "name=\"partial_images\"\r\n\r\n0",
    ] {
        assert!(wire.contains(expected), "missing {expected} in {wire}");
    }
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_images_reject_unsupported_inputs_without_dispatch() {
    let upstream = MockUpstream::spawn(json!({"unused":true})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-reject.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    for (path, extra) in [
        ("/openai/v1/images/generations", json!({"n":129})),
        ("/openai/v1/images/generations", json!({"n":0})),
        (
            "/openai/v1/images/generations",
            json!({"task_id":"queue-1"}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"callback_url":"https://example.invalid/hook"}),
        ),
        ("/openai/v1/images/edits", json!({"image":"file-1"})),
        (
            "/openai/v1/images/edits",
            json!({"image":"https://example.invalid/a.png","mask":"file-2"}),
        ),
        (
            "/openai/v1/images/edits",
            json!({"image":format!("data:image/jpeg;base64,{PNG}")}),
        ),
        (
            "/openai/v1/images/generations",
            json!({"extra_fields":{"nested":"x".repeat(20_000)}}),
        ),
    ] {
        let mut body = json!({"model":fixture.requested_model,"prompt":"draw"});
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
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
async fn r105_r109_newapi_images_invalid_or_async_result_fails_after_one_dispatch() {
    for (name, body) in [
        ("empty", json!({"created":1,"data":[]})),
        ("async", json!({"id":"task-1","status":"pending"})),
        (
            "bad-url",
            json!({"created":1,"data":[{"url":"file:///private.png"}]}),
        ),
        (
            "bad-base64",
            json!({"created":1,"data":[{"b64_json":"AA=="}]}),
        ),
        (
            "wrong-mime",
            json!({"created":1,"data":[{"b64_json":PNG,"media_type":"image/jpeg"}]}),
        ),
    ] {
        let upstream = MockUpstream::spawn(body).await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-newapi-images-{name}.sqlite"),
            ChannelType::NewApi,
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
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(upstream.requests().await.len(), 1);
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "ERROR", true)
            .await;
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_newapi_images_native_sse_counts_final_not_preview() {
    let stream = format!(
        "event: image_generation.partial_image\ndata: {{\"type\":\"image_generation.partial_image\",\"partial_image_index\":0,\"b64_json\":\"cHJldmlldw==\"}}\n\nevent: image_generation.completed\ndata: {{\"type\":\"image_generation.completed\",\"output_index\":0,\"b64_json\":\"{PNG}\",\"url\":\"\"}}\n\ndata: {{\"usage\":{{\"input_tokens\":3,\"output_tokens\":4,\"total_tokens\":7}}}}\n\nevent: image_generation.completed\ndata: {{\"type\":\"image_generation.completed\",\"output_index\":1,\"url\":\"https://example.invalid/two.png\"}}\n\ndata: [DONE]\n\n"
    );
    let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(stream)).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-stream.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw","stream":true,"n":3}),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let (_, body) = consume(response).await;
    let raw = body["raw"].as_str().unwrap_or_default();
    assert!(raw.contains("image_generation.partial_image"), "{raw}");
    assert!(raw.contains("image_generation.completed"), "{raw}");
    assert_eq!(
        raw.matches("image_generation.completed").count(),
        4,
        "{raw}"
    );
    assert!(raw.contains("\"usage\""), "{raw}");
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = QueryV2Repository::get_request(fixture.database(), request_id)
        .await
        .unwrap();
    let results = QueryV2Repository::load_image_results(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_images_repeated_terminal_is_one_fact() {
    let completed = format!(
        "event: image_generation.completed\ndata: {{\"type\":\"image_generation.completed\",\"id\":\"same\",\"data\":[{{\"b64_json\":\"{PNG}\"}}]}}\n\n"
    );
    let upstream = MockUpstream::spawn_raw(
        "text/event-stream",
        Bytes::from(format!("{completed}{completed}data: [DONE]\n\n")),
    )
    .await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-repeat.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw","stream":true}),
        )
        .await;
    assert_eq!(consume(response).await.0, StatusCode::OK);
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    fixture.app_state.flush_request_records().await;
    let record = QueryV2Repository::get_request(fixture.database(), request_id)
        .await
        .unwrap();
    let results = QueryV2Repository::load_image_results(fixture.database(), record.record_id)
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(upstream.requests().await.len(), 1);
    upstream.stop().await;
    fixture.close().await;
}

#[tokio::test]
async fn r105_r109_newapi_images_stream_error_and_early_eof_are_failed_dispatches() {
    for (name, stream) in [
        (
            "error",
            "event: image_generation.partial_image\ndata: {\"type\":\"image_generation.partial_image\",\"b64_json\":\"cHJldmlldw==\"}\n\nevent: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"failed\"}}\n\n",
        ),
        (
            "eof",
            "event: image_generation.partial_image\ndata: {\"type\":\"image_generation.partial_image\",\"b64_json\":\"cHJldmlldw==\"}\n\n",
        ),
    ] {
        let upstream = MockUpstream::spawn_raw("text/event-stream", Bytes::from(stream)).await;
        let fixture = ImageRouterFixture::new(
            &format!("r10509-newapi-images-stream-{name}.sqlite"),
            ChannelType::NewApi,
            &upstream.base_url,
            image_capabilities(),
        )
        .await;
        let (response, request_id) = fixture
            .post_json(
                "/openai/v1/images/generations",
                json!({"model":fixture.requested_model,"prompt":"draw","stream":true}),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let _ = axum::body::to_bytes(response.into_body(), usize::MAX).await;
        assert_eq!(upstream.requests().await.len(), 1);
        fixture
            .assert_v17(&request_id, "IMAGE_GENERATION", "ERROR", true)
            .await;
        upstream.stop().await;
        fixture.close().await;
    }
}

#[tokio::test]
async fn r105_r109_newapi_images_buffered_final_for_stream_becomes_terminal_sse() {
    let upstream = MockUpstream::spawn(json!({"created":1,"data":[{"b64_json":PNG}]})).await;
    let fixture = ImageRouterFixture::new(
        "r10509-newapi-images-buffered-stream.sqlite",
        ChannelType::NewApi,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"draw","stream":true}),
        )
        .await;
    assert_eq!(response.headers()[CONTENT_TYPE], "text/event-stream");
    let (status, body) = consume(response).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let raw = body["raw"].as_str().unwrap_or_default();
    assert!(
        raw.contains("image_generation.completed") && raw.ends_with("data: [DONE]\n\n"),
        "{raw}"
    );
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v17(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;
    upstream.stop().await;
    fixture.close().await;
}
