async fn assert_upstream_response_artifact_failure(
    app_state: &AppState,
    request_id: &str,
    expected_failure: ArtifactFailureCodeV4,
) {
    let artifacts =
        RequestRecordRepository::get_artifacts_by_request_id(&app_state.database(), request_id)
            .await
            .expect("response failure Artifact metadata should query");
    assert_eq!(artifacts.len(), 4);
    let manifest = &artifacts[2].initial_manifest;
    assert_eq!(
        manifest.artifact_kind(),
        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
    );
    assert_eq!(
        manifest.capture_outcome(),
        cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
    );
    assert_eq!(manifest.failure_code(), Some(expected_failure));
    assert_eq!(manifest.original_size_bytes(), None);
    assert_eq!(manifest.content_sha256(), None);
    assert_eq!(manifest.object_sha256(), None);
    assert_eq!(manifest.object_key(), None);
    assert_eq!(
        artifacts[3].initial_manifest.artifact_kind(),
        cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
    );
    assert_eq!(
        artifacts[3].initial_manifest.capture_outcome(),
        cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Complete
    );
}

pub(super) fn render_value(value: &Value, requested_model: &str) -> Value {
    match value {
        Value::String(value) if value == "$REQUESTED_MODEL" => {
            Value::String(requested_model.to_string())
        }
        Value::String(value) if value == "$UPSTREAM_MODEL" => {
            Value::String(UPSTREAM_MODEL.to_string())
        }
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| render_value(value, requested_model))
                .collect(),
        ),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), render_value(value, requested_model)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn render_request_id(value: &Value, request_id: &str) -> Value {
    match value {
        Value::String(value) if value == "$REQUEST_ID" => Value::String(request_id.to_string()),
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| render_request_id(value, request_id))
                .collect(),
        ),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(key, value)| (key.clone(), render_request_id(value, request_id)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn event_data_text(data: &Value) -> String {
    data.as_str()
        .map(ToString::to_string)
        .unwrap_or_else(|| serde_json::to_string(data).unwrap())
}

fn events_to_sse_bytes(events: &[GoldenEvent]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for event in events {
        if let Some(name) = &event.event {
            bytes.extend_from_slice(format!("event: {name}\n").as_bytes());
        }
        bytes.extend_from_slice(format!("data: {}\n\n", event_data_text(&event.data)).as_bytes());
    }
    bytes
}

fn gzip_bytes(body: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body).expect("gzip fixture should encode");
    encoder.finish().expect("gzip fixture should finish")
}

fn json_body_with_exact_serialized_size(size: usize) -> Value {
    let empty = json!({"padding": ""});
    let overhead = serde_json::to_vec(&empty).unwrap().len();
    assert!(size >= overhead);
    let body = json!({"padding": "x".repeat(size - overhead)});
    assert_eq!(serde_json::to_vec(&body).unwrap().len(), size);
    body
}

fn one_mib_non_stream_proxy_config(disclosure_limit: usize) -> ProxyRequestConfig {
    let mut config = ProxyRequestConfig::default();
    config.upstream_error_body_limit_bytes = disclosure_limit;
    config.non_stream_response.raw_body_limit_bytes = 1_048_576;
    config.non_stream_response.decoded_body_limit_bytes = 1_048_576;
    config
        .validate()
        .expect("test proxy limits should validate");
    config
}

fn sse_proxy_config(
    line_limit_bytes: usize,
    event_limit_bytes: usize,
    buffer_limit_bytes: usize,
    frame_count_limit: u64,
) -> ProxyRequestConfig {
    let mut config = ProxyRequestConfig::default();
    config.sse_response = crate::config::SseResponseConfig {
        line_limit_bytes,
        event_limit_bytes,
        buffer_limit_bytes,
        frame_count_limit,
        ..crate::config::SseResponseConfig::default()
    };
    config
        .validate()
        .expect("test SSE response limits should validate");
    config
}

fn one_mib_upstream_sse_body_proxy_config() -> ProxyRequestConfig {
    let mut config = ProxyRequestConfig::default();
    config.sse_response.line_limit_bytes = 131_072;
    config.sse_response.event_limit_bytes = 262_144;
    config.sse_response.buffer_limit_bytes = 2_097_152;
    config.sse_response.frame_count_limit = 10_000;
    config.sse_response.upstream_body_limit_bytes = 1_048_576;
    config
        .validate()
        .expect("1 MiB upstream SSE body test config should validate");
    config
}

fn one_mib_downstream_sse_body_proxy_config() -> ProxyRequestConfig {
    let mut config = ProxyRequestConfig::default();
    config.sse_response.downstream_body_limit_bytes = 1_048_576;
    config
        .validate()
        .expect("1 MiB downstream SSE body test config should validate");
    config
}

fn openai_content_event_with_sse_size(template: &GoldenEvent, target_size: usize) -> GoldenEvent {
    let mut event = template.clone();
    let content = event
        .data
        .pointer_mut("/choices/0/delta/content")
        .expect("OpenAI cancellation fixture must contain one delta content field");
    *content = Value::String(String::new());
    let base_size = events_to_sse_bytes(&[event.clone()]).len();
    assert!(base_size <= target_size);
    *event
        .data
        .pointer_mut("/choices/0/delta/content")
        .expect("OpenAI delta content field must remain available") =
        Value::String("x".repeat(target_size - base_size));
    assert_eq!(events_to_sse_bytes(&[event.clone()]).len(), target_size);
    event
}

fn append_comment_records_to_total_len(body: &mut Vec<u8>, target_len: usize) {
    assert!(body.len() <= target_len);
    while target_len - body.len() > 131_072 {
        body.push(b':');
        body.extend(std::iter::repeat_n(b'x', 65_533));
        body.extend_from_slice(b"\n\n");
    }
    let remaining = target_len - body.len();
    if remaining == 0 {
        return;
    }
    assert!(remaining >= 3);
    body.push(b':');
    body.extend(std::iter::repeat_n(b'y', remaining - 3));
    body.extend_from_slice(b"\n\n");
    assert_eq!(body.len(), target_len);
}

fn response_idle_timeout_proxy_config() -> ProxyRequestConfig {
    ProxyRequestConfig {
        timeouts: ProxyTimeoutConfig {
            request_send_seconds: 5,
            first_byte_seconds: 5,
            response_idle_seconds: 1,
            total_seconds: 5,
        },
        ..ProxyRequestConfig::default()
    }
}

fn first_byte_timeout_proxy_config() -> ProxyRequestConfig {
    ProxyRequestConfig {
        timeouts: ProxyTimeoutConfig {
            request_send_seconds: 5,
            first_byte_seconds: 1,
            response_idle_seconds: 5,
            total_seconds: 5,
        },
        ..ProxyRequestConfig::default()
    }
}

fn terminal_delivery_timeout_proxy_config() -> ProxyRequestConfig {
    ProxyRequestConfig {
        timeouts: ProxyTimeoutConfig {
            request_send_seconds: 5,
            first_byte_seconds: 5,
            response_idle_seconds: 5,
            total_seconds: 1,
        },
        ..ProxyRequestConfig::default()
    }
}

fn parse_downstream_sse_events(body: &[u8]) -> Vec<SseEvent> {
    let mut parser = SseParser::new(crate::config::SseResponseConfig::default());
    let mut frames = Vec::new();
    let mut next = parser.feed(body).expect("downstream SSE should parse");
    loop {
        match next {
            Some(SseFrame::Event(event)) => frames.push(event),
            Some(SseFrame::NonDispatch) => {}
            None => break,
        }
        next = parser.feed(&[]).expect("downstream SSE should drain");
    }
    while let Some(frame) = parser.finish().expect("downstream SSE EOF should parse") {
        if let SseFrame::Event(event) = frame {
            frames.push(event);
        }
    }
    frames
}

fn parse_downstream_events(
    _downstream_protocol: DownstreamProtocol,
    body: &[u8],
) -> Vec<GoldenEvent> {
    parse_downstream_sse_events(body)
        .into_iter()
        .map(|event| GoldenEvent {
            event: event.event,
            data: serde_json::from_str(&event.data).unwrap_or(Value::String(event.data)),
        })
        .collect()
}

fn normalize_value(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(normalize_value),
        Value::Object(values) => {
            values.remove("created_at");
            values.remove("completed_at");
            for (key, value) in values.iter_mut() {
                if matches!(key.as_str(), "id" | "item_id")
                    && value
                        .as_str()
                        .is_some_and(|value| value.starts_with("msg_"))
                {
                    *value = Value::String("$DYNAMIC_MESSAGE_ID".to_string());
                } else {
                    normalize_value(value);
                }
            }
        }
        _ => {}
    }
}

fn normalized(mut value: Value) -> Value {
    normalize_value(&mut value);
    value
}

fn normalized_events(events: Vec<GoldenEvent>) -> Vec<GoldenEvent> {
    events
        .into_iter()
        .map(|mut event| {
            normalize_value(&mut event.data);
            event
        })
        .collect()
}

fn stream_text(downstream_protocol: DownstreamProtocol, events: &[GoldenEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match downstream_protocol {
            DownstreamProtocol::Openai => event
                .data
                .pointer("/choices/0/delta/content")
                .and_then(Value::as_str),
            DownstreamProtocol::Responses => (event.data.get("type").and_then(Value::as_str)
                == Some("response.output_text.delta"))
            .then(|| event.data.get("delta").and_then(Value::as_str))
            .flatten(),
            DownstreamProtocol::Anthropic => {
                event.data.pointer("/delta/text").and_then(Value::as_str)
            }
            DownstreamProtocol::Gemini => event
                .data
                .pointer("/candidates/0/content/parts/0/text")
                .and_then(Value::as_str),
        })
        .collect()
}

fn assert_upstream(
    name: &str,
    fixture: &DirectExecutionFixture,
    captured: &[CapturedRequest],
    expected_path: &str,
    expected_query: Option<&str>,
    expected_body: &Value,
    requested_model: &str,
    expected_request_id: &str,
) {
    assert_eq!(captured.len(), 1, "{name}: exactly one upstream request");
    let request = &captured[0];
    assert_eq!(request.method, Method::POST, "{name}: upstream method");
    assert_eq!(request.path, expected_path, "{name}: upstream path");
    assert_eq!(
        request.query.as_deref(),
        expected_query,
        "{name}: upstream query"
    );
    let body: Value = serde_json::from_slice(&request.body).expect("upstream body should be JSON");
    assert_eq!(
        normalized(body),
        normalized(render_value(expected_body, requested_model)),
        "{name}: upstream body"
    );
    for (header, expected) in &fixture.upstream_headers {
        assert_eq!(
            request
                .headers
                .get(header)
                .and_then(|value| value.to_str().ok()),
            Some(expected.as_str()),
            "{name}: upstream header {header}"
        );
    }
    assert_eq!(
        request
            .headers
            .get(&X_REQUEST_ID)
            .and_then(|value| value.to_str().ok()),
        Some(expected_request_id),
        "{name}: upstream canonical request id"
    );
    assert!(
        request.headers.get(&X_CLIENT_REQUEST_ID).is_none(),
        "{name}: client request id must not be sent upstream"
    );
    for value in request.headers.values() {
        let value = value.to_str().unwrap_or_default();
        assert!(
            !value.starts_with(DOWNSTREAM_SECRET_MARKER),
            "{name}: downstream credential leaked upstream"
        );
    }
    assert!(
        !request
            .query
            .as_deref()
            .unwrap_or_default()
            .contains(DOWNSTREAM_SECRET_MARKER)
    );
}

fn assert_downstream_request_identity(response: &Response<Body>) -> String {
    let request_id = canonical_request_id(response);
    assert_ne!(request_id, "downstream-forged-request-id");
    assert_ne!(request_id, "upstream-forged-request-id");
    assert_eq!(
        response
            .headers()
            .get(&X_CLIENT_REQUEST_ID)
            .and_then(|value| value.to_str().ok()),
        Some(DIRECT_CLIENT_REQUEST_ID),
        "proxy response should echo only the validated downstream client id"
    );
    request_id
}

fn canonical_request_id(response: &Response<Body>) -> String {
    let request_id = response
        .headers()
        .get(&X_REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .expect("proxy response should include canonical request id");
    uuid::Uuid::parse_str(request_id).expect("canonical request id should be a UUID");
    request_id.to_string()
}

fn assert_request_record_common(
    router: &RouterFixture,
    fixture: &DirectExecutionFixture,
    record: &RequestRecordRow,
) {
    assert_request_record_common_with_runtime_ids(
        router,
        fixture,
        record,
        router.provider_key_id,
        router.provider_id,
        fixture_selection_reason(fixture),
    );
}

fn assert_request_record_common_with_runtime_ids(
    router: &RouterFixture,
    fixture: &DirectExecutionFixture,
    record: &RequestRecordRow,
    provider_key_id: i64,
    provider_id: i64,
    expected_selection_reason: cyder_domain::request_evidence::ChannelApiSelectionReason,
) {
    let upstream_protocol = fixture_upstream_protocol(&fixture);
    uuid::Uuid::parse_str(&record.request_id).expect("persisted request id should be a UUID");
    assert_eq!(
        record.client_request_id.as_deref(),
        Some(DIRECT_CLIENT_REQUEST_ID),
        "validated client request id should persist"
    );
    assert_eq!(record.operation, RequestOperation::Generation);
    assert_eq!(record.downstream_protocol, fixture.protocol);
    assert_eq!(record.upstream_protocol, Some(upstream_protocol));
    assert_eq!(record.provider_id, Some(router.provider_id));
    assert_eq!(record.provider_key_id, Some(provider_key_id));
    assert_eq!(record.model_id, Some(router.model_id));
    assert_eq!(record.model_kind, Some(ModelKind::Chat));
    assert_eq!(record.provider_id, Some(provider_id));
    assert_eq!(
        record.channel_type_for_test(),
        Some(fixture.channel_type.clone())
    );
    assert_eq!(
        record.channel_api_selection_reason_for_test(),
        Some(expected_selection_reason)
    );
    assert_eq!(
        record.provider_key.as_deref(),
        Some(router.provider_key.as_str())
    );
    assert_eq!(
        record.provider_name.as_deref(),
        Some(router.provider_name.as_str())
    );
    assert_eq!(
        record.model_name.as_deref(),
        Some(router.model_name.as_str())
    );
    assert_eq!(record.real_model_name.as_deref(), Some(UPSTREAM_MODEL));
    assert_eq!(record.client_ip.as_deref(), Some("127.0.0.1"));
}

fn assert_request_record_timing_order(record: &RequestRecordRow) {
    let sent = record
        .upstream_request_sent_after_ms
        .expect("upstream request timing should be persisted");
    let headers = record
        .upstream_response_headers_after_ms
        .expect("upstream response headers timing should be persisted");
    assert!(headers >= sent);
    if let Some(raw) = record.upstream_first_body_chunk_after_ms {
        assert!(raw >= headers);
    }
    if let Some(first_response_body) = record.first_response_body_after_ms {
        assert!(first_response_body >= sent);
        if let Some(raw) = record.upstream_first_body_chunk_after_ms {
            assert!(first_response_body >= raw);
        }
    }
    if let Some(first_token) = record.first_token_after_ms {
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        let raw = record
            .upstream_first_body_chunk_after_ms
            .expect("TTFT requires an upstream raw body timestamp");
        assert!(first_token >= raw);
    }
    if let Some(max_idle) = record.max_upstream_response_idle_ms {
        assert!(max_idle >= 0);
    }
    for stage in [
        record.upstream_response_headers_after_ms,
        record.upstream_first_body_chunk_after_ms,
        record.first_response_body_after_ms,
        record.first_token_after_ms,
    ]
    .into_iter()
    .flatten()
    {
        assert!(record.total_duration_ms >= stage);
    }
}

fn downstream_error_code(body: &Value, protocol: DownstreamProtocol) -> Option<&str> {
    assert!(
        body.get("code").is_none(),
        "legacy top-level code must be absent"
    );
    assert!(
        body.get("message").is_none(),
        "legacy top-level message must be absent"
    );
    match protocol {
        DownstreamProtocol::Openai
        | DownstreamProtocol::Responses
        | DownstreamProtocol::Anthropic => body["error"]["code"].as_str(),
        DownstreamProtocol::Gemini => {
            body["error"]["details"][0]["metadata"]["cyder_code"].as_str()
        }
    }
}

fn downstream_error_message(body: &Value) -> Option<&str> {
    body["error"]["message"].as_str()
}

fn assert_no_public_transform_diagnostics(response: &Response<Body>) {
    assert!(
        response
            .headers()
            .keys()
            .all(|name| !name.as_str().starts_with("x-cyder-")),
        "internal transform facts must not use downstream headers"
    );
}

fn assert_payload_free_transform_bytes(bytes: &[u8], private_marker: &str) {
    let rendered = String::from_utf8_lossy(bytes);
    for forbidden in [
        private_marker,
        "transform_diagnostic",
        "safe_summary",
        "sha256",
        "outcome_counts",
        "action_counts",
        "semantic_counts",
        "failure_origin",
        "reason_code",
    ] {
        assert!(
            !rendered.contains(forbidden),
            "downstream bytes must not expose {forbidden}"
        );
    }
}

fn assert_native_fatal_stream_event(
    protocol: DownstreamProtocol,
    event: &GoldenEvent,
    request_id: &str,
) {
    const CODE: &str = "upstream_response_error";
    const MESSAGE: &str = "The gateway could not read a valid response from the upstream provider.";
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(event.event, None);
            assert_eq!(event.data["error"]["code"], CODE);
            assert_eq!(event.data["error"]["type"], "server_error");
            assert_eq!(event.data["error"]["message"], MESSAGE);
            assert_eq!(event.data["request_id"], request_id);
        }
        DownstreamProtocol::Responses => {
            assert_eq!(event.event, None);
            assert_eq!(event.data["type"], "response.error");
            assert_eq!(event.data["error"]["code"], CODE);
            assert_eq!(event.data["error"]["type"], "server_error");
            assert_eq!(event.data["error"]["message"], MESSAGE);
            assert_eq!(event.data["request_id"], request_id);
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(event.event.as_deref(), Some("error"));
            assert_eq!(event.data["type"], "error");
            assert_eq!(event.data["error"]["code"], CODE);
            assert_eq!(event.data["error"]["type"], "api_error");
            assert_eq!(event.data["error"]["message"], MESSAGE);
            assert_eq!(event.data["request_id"], request_id);
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(event.event, None);
            assert_eq!(event.data["error"]["code"], 502);
            assert_eq!(event.data["error"]["status"], "UNKNOWN");
            assert_eq!(event.data["error"]["message"], MESSAGE);
            assert_eq!(
                event.data["error"]["details"][0]["reason"],
                "UPSTREAM_RESPONSE_ERROR"
            );
            assert_eq!(
                event.data["error"]["details"][0]["metadata"]["request_id"],
                request_id
            );
        }
    }

    let encoded = serde_json::to_string(&event.data).expect("terminal event should serialize");
    for forbidden in [
        "[DONE]",
        "message_stop",
        "response.completed",
        "transform_diagnostic",
        "operator_message",
        "safe_summary",
        "sha256",
        "malformed-upstream-private-marker",
    ] {
        assert!(
            !encoded.contains(forbidden),
            "forbidden terminal field: {forbidden}"
        );
    }
}

fn assert_gemini_advanced_cell(
    test_name: &'static str,
    protocol: DownstreamProtocol,
    capability: GeminiFixtureCapability,
) {
    let target = gemini_target_golden();
    let request_case = target
        .requests
        .into_iter()
        .find(|request| request.downstream == protocol)
        .expect("Gemini advanced request fixture for protocol");
    let advanced = request_case
        .advanced
        .into_iter()
        .find(|advanced| advanced.capability == capability)
        .expect("Gemini advanced capability fixture");
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("Gemini target fixture for advanced cell");
    let upstream_response = target.non_stream_response;
    let expected_reject = protocol != DownstreamProtocol::Gemini
        && matches!(
            capability,
            GeminiFixtureCapability::Tools | GeminiFixtureCapability::Reasoning
        );

    run_case(test_name, move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let transform = cyder_transform::transform_request_data(
            router.app_state.transform_context(),
            advanced.downstream_request.clone(),
            protocol,
            UpstreamProtocol::Gemini,
            false,
        );
        if expected_reject {
            let failure = transform.expect_err("strict cross-wire capability must be rejected");
            assert_eq!(
                Some(failure.reason_code.as_str()),
                advanced.expected_loss_reason.as_deref(),
                "{test_name}"
            );
            assert!(failure.summary.facts.iter().any(|fact| {
                fact.outcome == TransformOutcomeKind::ExplicitReject
                    && fact.action == cyder_domain::request_evidence::TransformAction::Reject
            }));
            let response = router
                .send(&fixture, false, &advanced.downstream_request)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{test_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("rejected Gemini advanced response should complete");
            assert!(upstream.requests().await.is_empty(), "{test_name}");
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{test_name}"
            );
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(record.terminal_stage, ExecutionStage::Transform);
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
            return;
        }
        let transformed = transform.expect("Gemini advanced cell must be sendable");
        cyder_transform::assess_generation_request(
            router.app_state.transform_context(),
            advanced.downstream_request.clone(),
            protocol,
            cyder_domain::channel::ChannelApiIdentity {
                channel_type: fixture.channel_type,
                api_id: cyder_domain::channel::ChannelApiId::GenerateContent,
            },
            UPSTREAM_MODEL,
            false,
        )
        .unwrap_or_else(|failure| {
            panic!(
                "{test_name}: request assessment rejected {:?}/{:?}/{:?}",
                failure.origin, failure.semantic_unit, failure.reason_code
            )
        });
        let controlled_facts = transformed
            .summary
            .facts
            .iter()
            .filter(|fact| {
                matches!(
                    fact.outcome,
                    TransformOutcomeKind::ControlledLossMinor
                        | TransformOutcomeKind::ControlledLossMajor
                )
            })
            .collect::<Vec<_>>();
        match advanced.status {
            GeminiFixtureCellStatus::ControlledLoss => {
                let expected_reason = advanced
                    .expected_loss_reason
                    .as_deref()
                    .expect("controlled-loss cell reason");
                assert!(
                    controlled_facts.iter().any(|fact| {
                        fact.reason_code.as_str() == expected_reason
                            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                    }),
                    "{test_name}: expected typed controlled loss {expected_reason}"
                );
                assert!(
                    controlled_facts
                        .iter()
                        .all(|fact| fact.safe_summary.is_none()),
                    "{test_name}: controlled-loss facts must be payload-free"
                );
            }
            GeminiFixtureCellStatus::Full => {
                assert!(
                    controlled_facts.is_empty(),
                    "{test_name}: same-wire full cell must not manufacture loss"
                );
                assert!(
                    transformed
                        .summary
                        .facts
                        .iter()
                        .all(|fact| fact.safe_summary.is_none()),
                    "{test_name}: same-wire facts remain payload-free"
                );
            }
        }

        let response = router
            .send(&fixture, false, &advanced.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK, "{test_name}");
        assert_no_public_transform_diagnostics(&response);
        let request_id = assert_downstream_request_identity(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Gemini advanced response should complete");
        let response_body: Value = serde_json::from_slice(&response_body)
            .expect("Gemini advanced downstream response should be JSON");
        assert_eq!(
            gemini_non_stream_text(protocol, &response_body),
            Some("baseline pong"),
            "{test_name}: response path executes"
        );
        let captured = upstream.requests().await;
        assert_upstream(
            test_name,
            &fixture,
            &captured,
            &fixture.request.upstream_path,
            None,
            &advanced.expected_upstream,
            &router.requested_model(),
            &request_id,
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            1,
            "{test_name}: one credential resolution"
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(log.request_id, request_id, "{test_name}");
        assert_request_record_common(&router, &fixture, &log);
        assert!(log.error_code.is_none(), "{test_name}");
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1, "{test_name}");
        assert_eq!(captured.len(), 1, "{test_name}: no retry/probe/upload");
        upstream.shutdown().await;
    });
}

macro_rules! gemini_advanced_cell_test {
    ($name:ident, $protocol:expr, $capability:expr) => {
        #[test]
        fn $name() {
            assert_gemini_advanced_cell(stringify!($name), $protocol, $capability);
        }
    };
}

gemini_advanced_cell_test!(
    openai_to_gemini_tools_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai,
    GeminiFixtureCapability::Tools
);
gemini_advanced_cell_test!(
    responses_to_gemini_tools_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses,
    GeminiFixtureCapability::Tools
);
gemini_advanced_cell_test!(
    anthropic_to_gemini_tools_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    GeminiFixtureCapability::Tools
);
gemini_advanced_cell_test!(
    gemini_to_gemini_tools_cell_is_full,
    DownstreamProtocol::Gemini,
    GeminiFixtureCapability::Tools
);
gemini_advanced_cell_test!(
    openai_to_gemini_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai,
    GeminiFixtureCapability::Reasoning
);
gemini_advanced_cell_test!(
    responses_to_gemini_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses,
    GeminiFixtureCapability::Reasoning
);
gemini_advanced_cell_test!(
    anthropic_to_gemini_reasoning_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    GeminiFixtureCapability::Reasoning
);
gemini_advanced_cell_test!(
    gemini_to_gemini_reasoning_cell_is_full,
    DownstreamProtocol::Gemini,
    GeminiFixtureCapability::Reasoning
);
gemini_advanced_cell_test!(
    openai_to_gemini_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai,
    GeminiFixtureCapability::Multimodal
);
gemini_advanced_cell_test!(
    responses_to_gemini_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses,
    GeminiFixtureCapability::Multimodal
);
gemini_advanced_cell_test!(
    anthropic_to_gemini_multimodal_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    GeminiFixtureCapability::Multimodal
);
gemini_advanced_cell_test!(
    gemini_to_gemini_multimodal_cell_is_full,
    DownstreamProtocol::Gemini,
    GeminiFixtureCapability::Multimodal
);
gemini_advanced_cell_test!(
    openai_to_gemini_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Openai,
    GeminiFixtureCapability::StructuredOutput
);
gemini_advanced_cell_test!(
    responses_to_gemini_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Responses,
    GeminiFixtureCapability::StructuredOutput
);
gemini_advanced_cell_test!(
    anthropic_to_gemini_structured_output_cell_has_typed_controlled_loss,
    DownstreamProtocol::Anthropic,
    GeminiFixtureCapability::StructuredOutput
);
gemini_advanced_cell_test!(
    gemini_to_gemini_structured_output_cell_is_full,
    DownstreamProtocol::Gemini,
    GeminiFixtureCapability::StructuredOutput
);

fn gemini_non_stream_text(protocol: DownstreamProtocol, body: &Value) -> Option<&str> {
    let pointer = match protocol {
        DownstreamProtocol::Openai => "/choices/0/message/content",
        DownstreamProtocol::Responses => "/output/0/content/0/text",
        DownstreamProtocol::Anthropic => "/content/0/text",
        DownstreamProtocol::Gemini => "/candidates/0/content/parts/0/text",
    };
    body.pointer(pointer).and_then(Value::as_str)
}

fn assert_gemini_non_stream_usage(protocol: DownstreamProtocol, body: &Value, case_name: &str) {
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(
                body.pointer("/usage/prompt_tokens"),
                Some(&json!(12)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usage/completion_tokens"),
                Some(&json!(9)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usage/total_tokens"),
                Some(&json!(21)),
                "{case_name}"
            );
        }
        DownstreamProtocol::Responses => {
            assert_eq!(
                body.pointer("/usage/input_tokens"),
                Some(&json!(12)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usage/output_tokens"),
                Some(&json!(9)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usage/total_tokens"),
                Some(&json!(21)),
                "{case_name}"
            );
        }
        DownstreamProtocol::Anthropic => {
            assert!(
                body.get("usage").is_none(),
                "{case_name}: Gemini cannot exactly project Anthropic cache-write usage"
            );
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(
                body.pointer("/usageMetadata/promptTokenCount"),
                Some(&json!(11)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usageMetadata/toolUsePromptTokenCount"),
                Some(&json!(1)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usageMetadata/candidatesTokenCount"),
                Some(&json!(7)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usageMetadata/thoughtsTokenCount"),
                Some(&json!(2)),
                "{case_name}"
            );
            assert_eq!(
                body.pointer("/usageMetadata/totalTokenCount"),
                Some(&json!(21)),
                "{case_name}"
            );
        }
    }
}

async fn assert_gemini_usage_fact(
    router: &RouterFixture,
    log: &RequestRecordRow,
    is_stream: bool,
    case_name: &str,
) {
    assert_gemini_usage_fact_values(
        router,
        log,
        [
            UsageValue::known(9, UsageEvidenceSource::DerivedExact).unwrap(),
            UsageValue::known(3, UsageEvidenceSource::ProviderReported).unwrap(),
            UsageValue::known(9, UsageEvidenceSource::DerivedExact).unwrap(),
        ],
        [
            UsageValue::known(2, UsageEvidenceSource::ProviderReported).unwrap(),
            (!is_stream)
                .then(|| UsageValue::known(3, UsageEvidenceSource::DerivedExact).unwrap())
                .unwrap_or(UsageValue::Unavailable),
            (!is_stream)
                .then(|| UsageValue::known(0, UsageEvidenceSource::DerivedExact).unwrap())
                .unwrap_or(UsageValue::Unavailable),
        ],
        UsageFinality::Final,
        case_name,
    )
    .await;
}

async fn assert_gemini_usage_fact_values(
    router: &RouterFixture,
    log: &RequestRecordRow,
    expected_tokens: [UsageValue; 3],
    expected_details: [UsageValue; 3],
    expected_finality: UsageFinality,
    case_name: &str,
) {
    let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
        &router.app_state.database(),
        log.internal_record_id(),
    )
    .await
    .expect("Gemini UsageFact should load")
    .expect("a dispatched Gemini request must retain one UsageFact");
    assert_eq!(fact.finality(), expected_finality, "{case_name}");
    for (meter, expected) in [
        (UsageMeter::TokenUncachedInput, expected_tokens[0]),
        (UsageMeter::TokenCacheRead, expected_tokens[1]),
        (UsageMeter::TokenOutput, expected_tokens[2]),
    ] {
        assert_eq!(fact.meters().get(meter), expected, "{case_name}: {meter}");
    }
    assert_eq!(
        fact.meters().get(UsageMeter::RequestCount),
        UsageValue::known(1, UsageEvidenceSource::DerivedExact).unwrap(),
        "{case_name}: request count",
    );
    for (detail, expected) in [
        (UsageDetail::ReasoningOutputTokens, expected_details[0]),
        (UsageDetail::ImageInputTokens, expected_details[1]),
        (UsageDetail::ImageOutputTokens, expected_details[2]),
    ] {
        assert_eq!(
            fact.details().get(detail),
            expected,
            "{case_name}: {detail}"
        );
    }
}

fn assert_gemini_success_stream_terminal(
    protocol: DownstreamProtocol,
    events: &[GoldenEvent],
    raw_body: &[u8],
    expected_gemini_events: &[GoldenEvent],
    case_name: &str,
) {
    match protocol {
        DownstreamProtocol::Openai => {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.data == json!("[DONE]"))
                    .count(),
                1,
                "{case_name}: one OpenAI done"
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| {
                        event.data.pointer("/choices/0/finish_reason") == Some(&json!("stop"))
                    })
                    .count(),
                1,
                "{case_name}: one OpenAI stop"
            );
        }
        DownstreamProtocol::Responses => {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.data["type"] == "response.completed")
                    .count(),
                1,
                "{case_name}: one Responses completion"
            );
            assert!(
                events
                    .iter()
                    .all(|event| event.data["type"] != "response.error"),
                "{case_name}"
            );
        }
        DownstreamProtocol::Anthropic => {
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.event.as_deref() == Some("message_start"))
                    .count(),
                1,
                "{case_name}: one Anthropic start"
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.event.as_deref() == Some("message_stop"))
                    .count(),
                1,
                "{case_name}: one Anthropic stop"
            );
            assert!(
                events
                    .iter()
                    .any(|event| event.data.pointer("/delta/stop_reason")
                        == Some(&json!("end_turn"))),
                "{case_name}"
            );
        }
        DownstreamProtocol::Gemini => {
            assert_eq!(
                events, expected_gemini_events,
                "{case_name}: raw Gemini stream"
            );
            assert!(
                !String::from_utf8_lossy(raw_body).contains("[DONE]"),
                "{case_name}: Gemini has no done marker"
            );
        }
    }
}
