use super::*;

#[test]
fn responses_target_materializes_native_requests_for_all_public_downstreams_and_modes() {
    for (name, fixture) in responses_target_fixtures() {
        for is_stream in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "responses-materialize-{name}-{}",
                if is_stream { "stream" } else { "non-stream" }
            );
            let runtime_name = case_name.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream = TestUpstream::spawn(ScriptedReply::Json {
                    status: StatusCode::TOO_MANY_REQUESTS,
                    body: fixture.error.upstream_response.clone(),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let downstream_request = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };

                let response = router.send(&fixture, is_stream, downstream_request).await;

                assert_eq!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS,
                    "{case_name}"
                );
                let request_id = assert_downstream_request_identity(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("upstream error response should be consumed");
                let captured = upstream.requests().await;
                let (expected_body, expected_path) = if is_stream {
                    (
                        &fixture.stream.upstream_request,
                        &fixture.stream.upstream_path,
                    )
                } else {
                    (&fixture.request.upstream, &fixture.request.upstream_path)
                };
                assert_upstream(
                    name,
                    &fixture,
                    &captured,
                    expected_path,
                    None,
                    expected_body,
                    &router.requested_model(),
                    &request_id,
                );
                assert_eq!(
                    captured[0]
                        .headers
                        .get("accept-encoding")
                        .and_then(|value| value.to_str().ok()),
                    Some(if is_stream {
                        "identity"
                    } else {
                        "gzip, identity"
                    }),
                    "{case_name}"
                );
                assert!(
                    !captured[0].headers.contains_key("x-api-key"),
                    "{case_name}"
                );
                assert!(
                    !captured[0].headers.contains_key("x-goog-api-key"),
                    "{case_name}"
                );
                assert_eq!(
                    router.app_state.secret_encryption().decrypt_call_count(),
                    1,
                    "{case_name}: one request resolves one Provider Key"
                );
                let log = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_request_record_common(&router, &fixture, &log);
                assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
                assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
                router.wait_for_api_key_lease_release().await;
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn responses_unversioned_create_alias_executes_the_same_native_contract() {
    let (_, mut fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Responses)
        .expect("Responses target fixture");
    fixture.downstream_path = "/responses/responses".to_string();

    run_case("responses-unversioned-create", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("unversioned Create response should read");
        assert!(String::from_utf8_lossy(&body).contains("baseline pong"));
        let captured = upstream.requests().await;
        assert_upstream(
            "responses-unversioned-create",
            &fixture,
            &captured,
            &fixture.request.upstream_path,
            None,
            &fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        let log = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_request_record_common(&router, &fixture, &log);
        router.wait_for_api_key_lease_release().await;
        assert_eq!(router.request_records().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn responses_public_routes_enforce_methods_before_authentication_without_side_effects() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Responses)
        .expect("Responses target fixture");

    run_case(
        "responses-route-method-boundary",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            for (method, path, expected_allow) in [
                (Method::GET, "/responses/responses", "POST"),
                (Method::GET, "/responses/v1/responses", "POST"),
                (Method::POST, "/responses/models", "GET,HEAD"),
                (Method::POST, "/responses/v1/models", "GET,HEAD"),
            ] {
                let response = router
                    .send_raw_method(
                        method,
                        path.to_string(),
                        Some(json!({"private": "route-method-private-marker"})),
                        None,
                    )
                    .await;
                assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
                assert_eq!(
                    response
                        .headers()
                        .get("allow")
                        .and_then(|value| value.to_str().ok()),
                    Some(expected_allow),
                    "{path}"
                );
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("method rejection should read");
                assert_payload_free_transform_bytes(&body, "route-method-private-marker");
                let body: Value = serde_json::from_slice(&body).expect("error should be JSON");
                assert_eq!(
                    downstream_error_code(&body, DownstreamProtocol::Responses),
                    Some("method_not_allowed_error"),
                    "{path}"
                );
            }

            router.app_state.flush_request_records().await;
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            assert!(router.request_records().await.is_empty());
            upstream.shutdown().await;
        },
    );
}

#[test]
fn responses_stateful_resource_paths_are_unregistered_and_have_zero_side_effects() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Responses)
        .expect("Responses target fixture");

    run_case(
        "responses-stateful-route-boundary",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            for prefix in ["/responses", "/responses/v1"] {
                for (method, suffix) in [
                    (Method::GET, "/responses/resp_route_private_marker"),
                    (Method::DELETE, "/responses/resp_route_private_marker"),
                    (
                        Method::GET,
                        "/responses/resp_route_private_marker/input_items",
                    ),
                    (Method::POST, "/responses/resp_route_private_marker/cancel"),
                    (Method::POST, "/conversations"),
                    (Method::GET, "/conversations/conv_route_private_marker"),
                    (Method::DELETE, "/conversations/conv_route_private_marker"),
                    (
                        Method::GET,
                        "/conversations/conv_route_private_marker/items",
                    ),
                    (
                        Method::POST,
                        "/conversations/conv_route_private_marker/items",
                    ),
                    (Method::GET, "/models/model_route_private_marker"),
                ] {
                    let path = format!("{prefix}{suffix}");
                    let body = (method != Method::GET).then(|| {
                        json!({
                            "input": "stateful-route-body-private-marker",
                            "metadata": {"private": true}
                        })
                    });
                    let response = router
                        .send_raw_method(method, path.clone(), body, Some(DownstreamAuth::Bearer))
                        .await;
                    assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
                    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("route-not-found response should read");
                    assert_payload_free_transform_bytes(&body, "route_private_marker");
                    assert_payload_free_transform_bytes(
                        &body,
                        "stateful-route-body-private-marker",
                    );
                    let body: Value = serde_json::from_slice(&body).expect("error should be JSON");
                    assert_eq!(
                        downstream_error_code(&body, DownstreamProtocol::Responses),
                        Some("route_not_found_error"),
                        "{path}"
                    );
                }
            }

            router.app_state.flush_request_records().await;
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            assert!(router.request_records().await.is_empty());
            upstream.shutdown().await;
        },
    );
}

#[test]
fn responses_non_stream_incomplete_succeeds_but_failed_and_illegal_finals_are_not() {
    let target = responses_target_golden();
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");

    for (case_name, mut upstream_body, expected_http, expected_log_status) in [
        (
            "responses-non-stream-incomplete",
            {
                let mut body = fixture.non_stream.upstream_response.clone();
                body["status"] = json!("incomplete");
                body["completed_at"] = Value::Null;
                body["incomplete_details"] = json!({"reason": "max_tokens"});
                body["output"][0]["status"] = json!("incomplete");
                body
            },
            StatusCode::OK,
            RequestRecordStatus::Success,
        ),
        (
            "responses-non-stream-failed",
            target.error.failed_response,
            StatusCode::OK,
            RequestRecordStatus::Error,
        ),
        (
            "responses-non-stream-illegal-in-progress",
            {
                let mut body = fixture.non_stream.upstream_response.clone();
                body["status"] = json!("in_progress");
                body
            },
            StatusCode::BAD_GATEWAY,
            RequestRecordStatus::Error,
        ),
    ] {
        let fixture = fixture.clone();
        upstream_body["vendor_extension"] = json!({"private": "terminal-marker"});
        let raw_body = serde_json::to_vec_pretty(&upstream_body).expect("response serializes");
        run_case(case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body: raw_body.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), expected_http, "{case_name}");
            let downstream_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("terminal response should read");
            if expected_http == StatusCode::OK {
                assert_eq!(downstream_body.as_ref(), raw_body.as_slice(), "{case_name}");
            } else {
                assert!(!String::from_utf8_lossy(&downstream_body).contains("terminal-marker"));
            }
            assert_eq!(upstream.requests().await.len(), 1, "{case_name}");
            let log = router.wait_for_record(expected_log_status.clone()).await;
            if expected_log_status == RequestRecordStatus::Success {
            } else {
                assert_eq!(log.error_code.as_deref(), Some("upstream_response_error"));
            }
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("Responses terminal UsageFact should load")
                .expect("a complete Responses application terminal must retain one UsageFact");
            assert_eq!(
                usage_fact.finality(),
                cyder_domain::usage::UsageFinality::Final
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_http_429_is_authentic_bounded_and_never_retried_for_all_downstreams() {
    const DISCLOSURE_LIMIT: usize = 1_024;
    const RAW_LIMIT: usize = 1_048_576;

    for (name, fixture) in responses_target_fixtures() {
        let case_name = format!("responses-target-{name}-http-429");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let marker = format!("responses-provider-private-marker-{name}");
            let mut upstream_body = marker.as_bytes().to_vec();
            upstream_body.resize(RAW_LIMIT + 1, b'x');
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::TOO_MANY_REQUESTS,
                content_type: Some("text/plain; private=discarded".to_string()),
                content_encoding: None,
                body: upstream_body,
            })
            .await;
            let mut router =
                RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
            router
                .replace_proxy_request_config(one_mib_non_stream_proxy_config(DISCLOSURE_LIMIT))
                .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(
                response.status(),
                StatusCode::TOO_MANY_REQUESTS,
                "{case_name}"
            );
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("bounded Responses target error should read");
            let body: Value = serde_json::from_slice(&body).expect("error should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_rate_limit_error"),
                "{case_name}"
            );
            assert_eq!(body["upstream_error"]["status"], 429, "{case_name}");
            assert_eq!(body["upstream_error"]["truncated"], true, "{case_name}");
            assert_eq!(
                body["upstream_error"]["captured_bytes"], DISCLOSURE_LIMIT,
                "{case_name}"
            );
            assert_eq!(
                body["upstream_error"]["limit_bytes"], DISCLOSURE_LIMIT,
                "{case_name}"
            );
            assert!(
                body["upstream_error"]["body_text"]
                    .as_str()
                    .is_some_and(|value| value.starts_with(&marker)),
                "{case_name}: bounded public extension should retain only the allowed prefix"
            );
            let captured = upstream.requests().await;
            assert_upstream(
                name,
                &fixture,
                &captured,
                &fixture.request.upstream_path,
                fixture.request.upstream_query.as_deref(),
                &fixture.request.upstream,
                &router.requested_model(),
                &request_id,
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_http_status, Some(429), "{case_name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_rate_limit_error"),
                "{case_name}"
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(&marker),
                "{case_name}: provider body must not enter persisted diagnostics"
            );
            let usage_fact =
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .expect("truncated Responses error UsageFact should load")
                .expect("a dispatched truncated error must retain one UsageFact");
            assert_eq!(
                usage_fact.finality(),
                UsageFinality::NonFinal,
                "{case_name}: an incomplete error body cannot finalize Usage"
            );
            router.wait_for_api_key_lease_release().await;
            assert_eq!(router.request_records().await.len(), 1, "{case_name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn responses_target_uses_the_terminal_upstream_model_name() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("Responses target fixture");
    run_case("responses-model-fallback", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::TOO_MANY_REQUESTS,
            body: fixture.error.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let upstream_model_name = "responses-terminal-upstream".to_string();
        router
            .update_model_upstream_name(upstream_model_name.clone())
            .await
            .expect("terminal upstream model name should update");

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("upstream error response should read");
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        let body: Value =
            serde_json::from_slice(&captured[0].body).expect("request should be JSON");
        assert_eq!(body["model"], upstream_model_name);
        assert_eq!(body["store"], false);
        assert_eq!(captured[0].path, "/v1/responses");
        router.wait_for_record(RequestRecordStatus::Error).await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn all_public_downstream_reasoning_controls_reach_the_responses_target() {
    let mut upstream_response = responses_target_golden().non_stream_response;
    upstream_response["output"] = json!([
        {"type":"reasoning","id":"rs_visible","content":[],
         "summary":[{"type":"summary_text","text":"visible summary"}],
         "encrypted_content":null},
        {"type":"message","id":"msg_answer","status":"completed","role":"assistant",
         "content":[{"type":"output_text","text":"reasoned answer","annotations":[],"logprobs":[]}]}
    ]);

    for (name, fixture) in responses_target_fixtures() {
        let upstream_response = upstream_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            let expected_effort = match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["reasoning_effort"] = json!("medium");
                    "medium"
                }
                DownstreamProtocol::Responses => {
                    request["reasoning"] = json!({"effort":"xhigh","summary":"detailed"});
                    "xhigh"
                }
                DownstreamProtocol::Anthropic => {
                    request["thinking"] = json!({"type":"adaptive","display":"summarized"});
                    request["output_config"] = json!({"effort":"high"});
                    "high"
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"]["thinkingConfig"] = json!({
                        "thinkingLevel":"low","includeThoughts":true
                    });
                    "low"
                }
            };

            let response = router.send(&fixture, false, &request).await;
            if response.status() != StatusCode::OK {
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                panic!("{name}: HTTP {status}: {}", String::from_utf8_lossy(&body));
            }
            assert_no_public_transform_diagnostics(&response);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("reasoning response should complete");
            let public = String::from_utf8_lossy(&response_body);
            assert!(public.contains("reasoned answer"), "{name}: {public}");
            if fixture.protocol == DownstreamProtocol::Openai {
                let public: Value = serde_json::from_slice(&response_body)
                    .expect("OpenAI reasoning response should be JSON");
                assert_eq!(
                    public.pointer("/choices/0/message/content"),
                    Some(&json!("reasoned answer")),
                    "{name}: answer text remains distinct"
                );
                assert_eq!(
                    public.pointer("/choices/0/message/reasoning_content"),
                    Some(&json!("visible summary")),
                    "{name}: reasoning uses the dedicated field"
                );
            } else {
                assert!(
                    public.contains("visible summary"),
                    "{name}: caller-visible reasoning"
                );
            }

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: exactly one Responses call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("Responses target request should be JSON");
            assert_eq!(body["reasoning"]["effort"], expected_effort, "{name}");
            assert_eq!(body["store"], false, "{name}");
            if fixture.protocol == DownstreamProtocol::Responses {
                assert_eq!(body["reasoning"]["summary"], "detailed", "{name}");
            } else {
                assert!(
                    body["reasoning"].get("summary").is_none_or(Value::is_null),
                    "{name}"
                );
            }
            let serialized = serde_json::to_string(&body).expect("JSON");
            assert!(!serialized.contains("display"), "{name}");
            assert!(!serialized.contains("includeThoughts"), "{name}");

            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstream_multimodal_inputs_reach_the_responses_target() {
    let upstream_response = responses_target_golden().non_stream_response;

    for (name, fixture) in responses_target_fixtures() {
        let upstream_response = upstream_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["messages"] = json!([{
                        "role":"user","content":[
                            {"type":"image_url","image_url":{"url":"https://example.com/image.png","detail":"high"}},
                            {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}},
                            {"type":"input_audio","input_audio":{"data":"UklGRg==","format":"wav"}},
                            {"type":"file","file":{"filename":"report.pdf","file_data":"JVBERi0="}},
                            {"type":"file","file":{"file_id":"file_same_target"}}
                        ]
                    }]);
                }
                DownstreamProtocol::Responses => {
                    request["input"] = json!([{
                        "type":"message","role":"user","content":[
                            {"type":"input_image","image_url":"data:image/webp;base64,ZmFrZQ==","detail":"low"},
                            {"type":"input_audio","input_audio":{"data":"SUQz","format":"mp3"}},
                            {"type":"input_file","filename":"notes.md","file_data":"IyBub3Rlcw=="},
                            {"type":"input_file","file_id":"file_same_target"}
                        ]
                    }]);
                }
                DownstreamProtocol::Anthropic => {
                    request["messages"] = json!([{
                        "role":"user","content":[
                            {"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"ZmFrZQ=="}},
                            {"type":"image","source":{"type":"url","url":"https://example.com/image.webp"}},
                            {"type":"document","source":{"type":"base64","media_type":"text/csv","data":"YSxi"},"title":"table.csv"}
                        ]
                    }]);
                }
                DownstreamProtocol::Gemini => {
                    request["contents"] = json!([{
                        "role":"user","parts":[
                            {"inlineData":{"mimeType":"image/png","data":"ZmFrZQ==","displayName":"preview.png"}},
                            {"inlineData":{"mimeType":"audio/mpeg","data":"SUQz","displayName":"voice.mp3"}},
                            {"inlineData":{"mimeType":"application/json","data":"e30=","displayName":"data.json"}},
                            {"fileData":{"mimeType":"image/jpeg","fileUri":"https://example.com/image.jpg","displayName":"preview.jpg"}}
                        ]
                    }]);
                }
            }

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            assert_no_public_transform_diagnostics(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal response should complete");

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: no upload, probe, or retry call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("Responses target request should be JSON");
            assert_eq!(body["store"], false, "{name}");
            let parts = body["input"]
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .find_map(|item| item.get("content").and_then(Value::as_array))
                })
                .expect("Responses target should receive typed message content");
            assert!(
                parts.iter().any(|part| part["type"] == "input_image"),
                "{name}"
            );
            assert!(
                parts.iter().any(|part| part["type"] == "input_file"),
                "{name}"
            );
            if fixture.protocol != DownstreamProtocol::Anthropic {
                assert!(
                    parts.iter().any(|part| part["type"] == "input_audio"),
                    "{name}"
                );
            }
            if fixture.protocol == DownstreamProtocol::Openai {
                assert!(
                    parts
                        .iter()
                        .any(|part| { part["type"] == "input_image" && part["detail"] == "high" })
                );
            }
            let serialized = serde_json::to_string(&body).expect("JSON");
            assert!(!serialized.contains("file_data: "), "{name}");
            assert!(!serialized.contains("displayName"), "{name}");

            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstream_structured_outputs_reach_the_responses_target() {
    let upstream_response = responses_target_golden().non_stream_response;

    for (name, fixture) in responses_target_fixtures() {
        let upstream_response = upstream_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let schema = json!({
                "type":"object",
                "properties":{"answer":{"type":"string","minLength":2}},
                "required":["answer"],
                "additionalProperties":false
            });
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["response_format"] = json!({
                        "type":"json_schema","json_schema":{
                            "name":"answer_contract","description":"An answer",
                            "schema":schema,"strict":true
                        }
                    });
                }
                DownstreamProtocol::Responses => {
                    request["text"] = json!({"format":{
                        "type":"json_schema","name":"answer_contract",
                        "description":"An answer","schema":schema,"strict":true
                    }});
                }
                DownstreamProtocol::Anthropic => {
                    request["output_config"] = json!({"format":{
                        "type":"json_schema","schema":schema
                    }});
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"] = json!({"responseFormat":{"text":{
                        "mimeType":"application/json","schema":{
                            "type":"object","propertyOrdering":["answer"],
                            "properties":{"answer":{
                                "type":"string","minLength":2,"propertyOrdering":[]
                            }},
                            "required":["answer"],"additionalProperties":false
                        }
                    }}});
                }
            }

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            assert_no_public_transform_diagnostics(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured response should complete without gateway schema validation");

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: exactly one Responses call");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("Responses target request should be JSON");
            assert_eq!(body["store"], false, "{name}");
            let format = &body["text"]["format"];
            assert_eq!(format["type"], "json_schema", "{name}");
            assert_eq!(format["strict"], true, "{name}");
            assert_eq!(
                format["schema"]["properties"]["answer"]["minLength"], 2,
                "{name}"
            );
            assert!(
                format["name"]
                    .as_str()
                    .is_some_and(|value| !value.is_empty()),
                "{name}: explicit or stable synthesized name"
            );
            if matches!(
                fixture.protocol,
                DownstreamProtocol::Openai | DownstreamProtocol::Responses
            ) {
                assert_eq!(format["name"], "answer_contract", "{name}");
                assert_eq!(format["description"], "An answer", "{name}");
            }
            if fixture.protocol == DownstreamProtocol::Gemini {
                assert!(!format["schema"].to_string().contains("propertyOrdering"));
            }

            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstream_portable_tool_lifecycles_reach_the_responses_target() {
    let mut upstream_response = responses_target_golden().non_stream_response;
    upstream_response["output"] = json!([{
        "type":"function_call",
        "id":"fc_model_lookup",
        "call_id":"model-call-lookup",
        "name":"lookup",
        "arguments":"{\"city\":\"London\"}",
        "status":"completed"
    }]);

    for (name, fixture) in responses_target_fixtures() {
        let upstream_response = upstream_response.clone();
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["messages"] = json!([
                        {"role":"assistant","content":null,"tool_calls":[
                            {"id":"openai-weather","type":"function","function":{"name":"weather","arguments":"{\"city\":\"Paris\"}"}},
                            {"id":"openai-time","type":"function","function":{"name":"time","arguments":"{\"zone\":\"UTC\"}"}}
                        ]},
                        {"role":"tool","tool_call_id":"openai-weather","content":"{\"temp\":21}"},
                        {"role":"tool","tool_call_id":"openai-time","content":"12:00"}
                    ]);
                    request["tools"] = json!([
                        {"type":"function","function":{"name":"weather","description":"lookup weather","parameters":{"type":"object"},"strict":true}},
                        {"type":"function","function":{"name":"time","parameters":{"type":"object"},"strict":false}}
                    ]);
                    request["tool_choice"] = json!({"type":"allowed_tools","allowed_tools":{
                        "mode":"required","tools":[
                            {"type":"function","function":{"name":"weather"}},
                            {"type":"function","function":{"name":"time"}}
                        ]
                    }});
                    request["parallel_tool_calls"] = json!(false);
                }
                DownstreamProtocol::Responses => {
                    request["input"] = json!([
                        {"type":"function_call","id":"fc-weather","call_id":"responses-weather","name":"weather","arguments":"{\"city\":\"Paris\"}"},
                        {"type":"function_call","id":"fc-time","call_id":"responses-time","name":"time","arguments":"{\"zone\":\"UTC\"}"},
                        {"type":"function_call_output","id":"fco-weather","call_id":"responses-weather","output":{"temp":21}},
                        {"type":"function_call_output","id":"fco-time","call_id":"responses-time","output":"12:00"}
                    ]);
                    request["tools"] = json!([
                        {"type":"function","name":"weather","description":"lookup weather","parameters":{"type":"object"},"strict":true},
                        {"type":"function","name":"time","parameters":{"type":"object"},"strict":false}
                    ]);
                    request["tool_choice"] = json!({"type":"allowed_tools","mode":"required","tools":[
                        {"type":"function","name":"weather"},
                        {"type":"function","name":"time"}
                    ]});
                    request["parallel_tool_calls"] = json!(false);
                }
                DownstreamProtocol::Anthropic => {
                    request["messages"] = json!([
                        {"role":"assistant","content":[
                            {"type":"tool_use","id":"anthropic-weather","name":"weather","input":{"city":"Paris"}},
                            {"type":"tool_use","id":"anthropic-time","name":"time","input":{"zone":"UTC"}}
                        ]},
                        {"role":"user","content":[
                            {"type":"tool_result","tool_use_id":"anthropic-weather","content":"{\"temp\":21}"},
                            {"type":"tool_result","tool_use_id":"anthropic-time","content":"12:00"}
                        ]}
                    ]);
                    request["tools"] = json!([
                        {"name":"weather","description":"lookup weather","input_schema":{"type":"object"},"strict":true},
                        {"name":"time","input_schema":{"type":"object"},"strict":false}
                    ]);
                    request["tool_choice"] = json!({
                        "type":"tool","name":"weather","disable_parallel_tool_use":true
                    });
                }
                DownstreamProtocol::Gemini => {
                    request["contents"] = json!([
                        {"role":"model","parts":[
                            {"functionCall":{"name":"weather","args":{"city":"Paris"}}},
                            {"functionCall":{"name":"time","args":{"zone":"UTC"}}}
                        ]},
                        {"role":"user","parts":[
                            {"functionResponse":{"name":"weather","response":{"temp":21}}},
                            {"functionResponse":{"name":"time","response":{"result":"12:00"}}}
                        ]}
                    ]);
                    request["tools"] = json!([{"functionDeclarations":[
                        {"name":"weather","description":"lookup weather","parameters":{"type":"object"}},
                        {"name":"time","parameters":{"type":"object"}}
                    ]}]);
                    request["toolConfig"] = json!({"functionCallingConfig":{
                        "mode":"ANY","allowedFunctionNames":["weather","time"]
                    }});
                }
            }

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::OK, "{name}");
            let response_body: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("tool response should complete"),
            )
            .expect("downstream tool response should be JSON");

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1, "{name}: exactly one Responses call");
            assert_eq!(captured[0].path, "/v1/responses", "{name}");
            let body: Value = serde_json::from_slice(&captured[0].body)
                .expect("Responses target request should be JSON");
            assert_eq!(body["store"], false, "{name}");
            assert_eq!(body["tools"][0]["name"], "weather", "{name}");
            assert_eq!(body["tools"][0]["description"], "lookup weather", "{name}");
            assert_eq!(
                body["tools"][0]["parameters"],
                json!({"type":"object"}),
                "{name}"
            );
            assert_eq!(body["tools"][0]["strict"], true, "{name}");
            if fixture.protocol != DownstreamProtocol::Gemini {
                assert_eq!(body["parallel_tool_calls"], false, "{name}");
            }
            assert_eq!(
                body["input"][0]["call_id"], body["input"][2]["call_id"],
                "{name}"
            );
            assert_eq!(
                body["input"][1]["call_id"], body["input"][3]["call_id"],
                "{name}"
            );
            assert_ne!(
                body["input"][0]["call_id"], body["input"][1]["call_id"],
                "{name}"
            );

            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    assert_eq!(response_body["choices"][0]["finish_reason"], "tool_calls");
                    assert_eq!(
                        response_body["choices"][0]["message"]["tool_calls"][0]["id"],
                        "model-call-lookup"
                    );
                    assert_eq!(
                        response_body["choices"][0]["message"]["tool_calls"][0]["function"]["name"],
                        "lookup"
                    );
                }
                DownstreamProtocol::Responses => {
                    assert_eq!(response_body["status"], "completed");
                    assert_eq!(response_body["output"][0]["call_id"], "model-call-lookup");
                }
                DownstreamProtocol::Anthropic => {
                    assert_eq!(response_body["stop_reason"], "tool_use");
                    assert_eq!(response_body["content"][0]["id"], "model-call-lookup");
                    assert_eq!(response_body["content"][0]["name"], "lookup");
                }
                DownstreamProtocol::Gemini => {
                    assert_eq!(
                        response_body["candidates"][0]["content"]["parts"][0]["functionCall"]["name"],
                        "lookup"
                    );
                    assert_eq!(
                        response_body["candidates"][0]["content"]["parts"][0]["functionCall"]["args"],
                        json!({"city":"London"})
                    );
                }
            }
            upstream.shutdown().await;
        });
    }
}

#[test]
fn anthropic_max_effort_is_refused_before_an_ordinary_responses_dispatch() {
    let (_, fixture) = responses_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Anthropic)
        .unwrap();
    run_case(
        "anthropic-max-responses-refusal",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let mut request = fixture.request.downstream.clone();
            request["thinking"] = json!({"type":"adaptive"});
            request["output_config"] = json!({"effort":"max"});
            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_outcome, UpstreamOutcome::NotDispatched);
            assert!(upstream.requests().await.is_empty());
            assert!(
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    log.internal_record_id(),
                )
                .await
                .unwrap()
                .is_none()
            );
            upstream.shutdown().await;
        },
    );
}
