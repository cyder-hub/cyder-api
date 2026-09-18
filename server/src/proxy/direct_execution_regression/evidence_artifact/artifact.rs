use super::*;

#[test]
fn r3_19_three_cross_wire_requests_capture_ordered_roles_and_generation_controls_once() {
    let response = gemini_target_golden().non_stream_response;
    for (case_name, protocol, downstream_request, expected_upstream) in [
        (
            "openai",
            DownstreamProtocol::Openai,
            json!({
                "model":"$REQUESTED_MODEL",
                "messages":[
                    {"role":"system","content":"system-one"},
                    {"role":"developer","content":"developer-two"},
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"}
                ],
                "temperature":0.7,
                "max_completion_tokens":64,
                "top_p":0.8,
                "stop":["STOP"],
                "seed":7,
                "presence_penalty":0.25,
                "frequency_penalty":-0.5,
                "n":1
            }),
            json!({
                "systemInstruction":{"parts":[{"text":"system-one"},{"text":"developer-two"}]},
                "contents":[
                    {"role":"user","parts":[{"text":"user-one"},{"text":"user-two"}]},
                    {"role":"model","parts":[{"text":"assistant-three"}]}
                ],
                "generationConfig":{
                    "candidateCount":1,"temperature":0.7,"maxOutputTokens":64,"topP":0.8,
                    "seed":7,"presencePenalty":0.25,"frequencyPenalty":-0.5,
                    "stopSequences":["STOP"]
                }
            }),
        ),
        (
            "responses",
            DownstreamProtocol::Responses,
            json!({
                "model":"$REQUESTED_MODEL",
                "instructions":"system-one",
                "input":[
                    {"role":"developer","content":"developer-two"},
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"}
                ],
                "temperature":0.6,"max_output_tokens":63,"top_p":0.75
            }),
            json!({
                "systemInstruction":{"parts":[{"text":"system-one"},{"text":"developer-two"}]},
                "contents":[
                    {"role":"user","parts":[{"text":"user-one"},{"text":"user-two"}]},
                    {"role":"model","parts":[{"text":"assistant-three"}]}
                ],
                "generationConfig":{"candidateCount":1,"temperature":0.6,"maxOutputTokens":63,"topP":0.75}
            }),
        ),
        (
            "anthropic",
            DownstreamProtocol::Anthropic,
            json!({
                "model":"$REQUESTED_MODEL",
                "system":"system-one",
                "messages":[
                    {"role":"user","content":"user-one"},
                    {"role":"user","content":"user-two"},
                    {"role":"assistant","content":"assistant-three"}
                ],
                "temperature":0.5,"max_tokens":62,"top_p":0.7,"top_k":31,
                "stop_sequences":["STOP"]
            }),
            json!({
                "systemInstruction":{"parts":[{"text":"system-one"}]},
                "contents":[
                    {"role":"user","parts":[{"text":"user-one"},{"text":"user-two"}]},
                    {"role":"model","parts":[{"text":"assistant-three"}]}
                ],
                "generationConfig":{
                    "candidateCount":1,"temperature":0.5,"maxOutputTokens":62,"topP":0.7,
                    "topK":31,"stopSequences":["STOP"]
                }
            }),
        ),
    ] {
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .expect("Gemini target fixture for downstream protocol");
        let upstream_response = response.clone();
        let runtime_name = format!("r3-19-gemini-portable-request-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router.send(&fixture, false, &downstream_request).await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("portable response should complete");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{case_name}");
            let captured: Value = serde_json::from_slice(&requests[0].body)
                .expect("captured Gemini request should be JSON");
            assert_eq!(captured, expected_upstream, "{case_name}");
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 1);
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_cross_wire_strict_tools_reject_and_native_gemini_captures_once() {
    let target = gemini_target_golden();
    let upstream_response = target.non_stream_response.clone();
    for request_case in target.requests {
        let advanced = request_case
            .advanced
            .iter()
            .find(|advanced| advanced.capability == GeminiFixtureCapability::Tools)
            .expect("Gemini tools fixture")
            .clone();
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == request_case.downstream)
            .expect("Gemini target fixture for tools cell");
        let upstream_response = upstream_response.clone();
        let case_name = format!("r3-19-gemini-tools-{:?}", request_case.downstream);
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &advanced.downstream_request)
                .await;

            if request_case.downstream != DownstreamProtocol::Gemini {
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("strict tools rejection should complete");
                assert!(upstream.requests().await.is_empty(), "{case_name}");
                router.wait_for_record(RequestRecordStatus::Error).await;
                upstream.shutdown().await;
                return;
            }
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("tools response should complete");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{case_name}");
            let body: Value = serde_json::from_slice(&requests[0].body)
                .expect("captured Gemini tools request should be JSON");
            assert_eq!(
                body,
                render_value(&advanced.expected_upstream, &router.requested_model()),
                "{case_name}"
            );
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_cross_wire_reasoning_rejects_and_native_gemini_captures_once() {
    let target = gemini_target_golden();
    let upstream_response = target.non_stream_response.clone();
    for request_case in target.requests {
        let advanced = request_case
            .advanced
            .iter()
            .find(|advanced| advanced.capability == GeminiFixtureCapability::Reasoning)
            .expect("Gemini reasoning fixture")
            .clone();
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == request_case.downstream)
            .expect("Gemini target fixture for reasoning cell");
        let upstream_response = upstream_response.clone();
        let case_name = format!("r3-19-gemini-reasoning-{:?}", request_case.downstream);
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &advanced.downstream_request)
                .await;

            if request_case.downstream != DownstreamProtocol::Gemini {
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("reasoning rejection should complete");
                assert!(upstream.requests().await.is_empty(), "{case_name}");
                router.wait_for_record(RequestRecordStatus::Error).await;
                upstream.shutdown().await;
                return;
            }
            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("reasoning response should complete");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{case_name}");
            let body: Value = serde_json::from_slice(&requests[0].body)
                .expect("captured Gemini reasoning request should be JSON");
            assert_eq!(
                body,
                render_value(&advanced.expected_upstream, &router.requested_model()),
                "{case_name}"
            );
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_four_multimodal_cells_capture_only_native_gemini_inline_data_once() {
    let target = gemini_target_golden();
    let upstream_response = target.non_stream_response.clone();
    for request_case in target.requests {
        let advanced = request_case
            .advanced
            .iter()
            .find(|advanced| advanced.capability == GeminiFixtureCapability::Multimodal)
            .expect("Gemini multimodal fixture")
            .clone();
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == request_case.downstream)
            .expect("Gemini target fixture for multimodal cell");
        let upstream_response = upstream_response.clone();
        let case_name = format!("r3-19-gemini-multimodal-{:?}", request_case.downstream);
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let transformed = cyder_transform::transform_request_data(
                router.app_state.transform_context(),
                advanced.downstream_request.clone(),
                fixture.protocol,
                UpstreamProtocol::Gemini,
                false,
            )
            .expect("multimodal cell must be sendable");
            match advanced.status {
                GeminiFixtureCellStatus::ControlledLoss => {
                    let expected_reason = advanced
                        .expected_loss_reason
                        .as_deref()
                        .expect("controlled-loss media fixture reason");
                    assert!(transformed.summary.facts.iter().any(|fact| {
                        fact.reason_code.as_str() == expected_reason
                            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                            && fact.safe_summary.is_none()
                    }));
                }
                GeminiFixtureCellStatus::Full => {
                    assert!(transformed.summary.facts.iter().all(|fact| !matches!(
                        fact.outcome,
                        TransformOutcomeKind::ControlledLossMinor
                            | TransformOutcomeKind::ControlledLossMajor
                    )))
                }
            }

            let response = router
                .send(&fixture, false, &advanced.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal response should complete");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{case_name}: no upload, probe, or retry");
            let body: Value = serde_json::from_slice(&requests[0].body)
                .expect("captured Gemini multimodal request should be JSON");
            assert_eq!(
                body,
                render_value(&advanced.expected_upstream, &router.requested_model()),
                "{case_name}"
            );
            if fixture.protocol != DownstreamProtocol::Gemini {
                for inline_data in body["contents"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|content| content["parts"].as_array().into_iter().flatten())
                    .filter_map(|part| part.get("inlineData"))
                {
                    assert!(inline_data.as_object().is_some_and(|object| {
                        object.len() == 2
                            && object.contains_key("mimeType")
                            && object.contains_key("data")
                    }));
                }
                assert!(!body.to_string().contains("fileData"));
            }
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_four_structured_output_cells_capture_native_gemini_requests_once() {
    let target = gemini_target_golden();
    let upstream_response = target.non_stream_response.clone();
    for request_case in target.requests {
        let advanced = request_case
            .advanced
            .iter()
            .find(|advanced| advanced.capability == GeminiFixtureCapability::StructuredOutput)
            .expect("Gemini structured output fixture")
            .clone();
        let (_, fixture) = gemini_target_fixtures()
            .into_iter()
            .find(|(_, fixture)| fixture.protocol == request_case.downstream)
            .expect("Gemini target fixture for structured output cell");
        let upstream_response = upstream_response.clone();
        let case_name = format!(
            "r3-19-gemini-structured-output-{:?}",
            request_case.downstream
        );
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let transformed = cyder_transform::transform_request_data(
                router.app_state.transform_context(),
                advanced.downstream_request.clone(),
                fixture.protocol,
                UpstreamProtocol::Gemini,
                false,
            )
            .expect("structured output cell must be sendable");
            match advanced.status {
                GeminiFixtureCellStatus::ControlledLoss => {
                    let expected_reason = advanced
                        .expected_loss_reason
                        .as_deref()
                        .expect("controlled-loss structured output reason");
                    assert!(transformed.summary.facts.iter().any(|fact| {
                        fact.reason_code.as_str() == expected_reason
                            && fact.outcome == TransformOutcomeKind::ControlledLossMinor
                            && fact.safe_summary.is_none()
                    }));
                }
                GeminiFixtureCellStatus::Full => {
                    assert!(transformed.summary.facts.iter().all(|fact| !matches!(
                        fact.outcome,
                        TransformOutcomeKind::ControlledLossMinor
                            | TransformOutcomeKind::ControlledLossMajor
                    )))
                }
            }

            let response = router
                .send(&fixture, false, &advanced.downstream_request)
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{case_name}");
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured output response should complete");
            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{case_name}");
            let body: Value = serde_json::from_slice(&requests[0].body)
                .expect("captured Gemini structured output request should be JSON");
            assert_eq!(
                body,
                render_value(&advanced.expected_upstream, &router.requested_model()),
                "{case_name}"
            );
            if fixture.protocol != DownstreamProtocol::Gemini {
                let config = &body["generationConfig"];
                assert_eq!(config["responseMimeType"], "application/json");
                assert!(config["responseJsonSchema"].is_object());
                assert!(config.get("responseSchema").is_none());
                assert!(config.get("responseFormat").is_none());
            }
            router.wait_for_record(RequestRecordStatus::Success).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn upstream_stream_artifact_preserves_raw_records_and_normal_eof_tail() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let data = serde_json::to_vec(&fixture.cancellation.first_upstream_event.data).unwrap();
        let mut raw = b"\xef\xbb\xbf: audit\r\nunknown: raw\rid: only\nretry: 7\r\n\r\n\n".to_vec();
        raw.extend_from_slice(b"data: ");
        raw.extend_from_slice(&data);
        raw.extend_from_slice(b"\r\n\r\n");
        raw.extend_from_slice(b": eof-tail\r\nid: pending");
        let chunks = vec![
            raw[..1].to_vec(),
            raw[1..17].to_vec(),
            raw[17..raw.len() - 5].to_vec(),
            raw[raw.len() - 5..].to_vec(),
        ];
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks,
            hang_after_chunks: false,
            dropped: None,
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let mut produced = Vec::new();
        while timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("normal EOF response should terminate")
            .is_some_and(|frame| {
                if let Ok(bytes) = frame {
                    produced.extend_from_slice(&bytes);
                }
                true
            })
        {}
        router.wait_for_record(RequestRecordStatus::Success).await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Complete,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ExecutionInterrupted),
        )
        .await;
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await,
            Bytes::from(raw)
        );
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await,
            Bytes::from(produced)
        );
        upstream.shutdown().await;
    });
}

#[test]
fn upstream_stream_artifact_discards_unclosed_tail_on_client_cancel() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let complete = events_to_sse_bytes(&[fixture.cancellation.first_upstream_event.clone()]);
        let mut raw = complete.clone();
        raw.extend_from_slice(b"data: pending-without-blank-line");
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: vec![raw],
            hang_after_chunks: true,
            dropped: Some(Arc::clone(&dropped)),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        let request_id = assert_downstream_request_identity(&response);
        let mut body = response.into_body().into_data_stream();
        let first = timeout(WAIT_TIMEOUT, body.next())
            .await
            .expect("first downstream event deadline")
            .expect("first downstream event")
            .expect("first downstream event should be readable");
        assert!(!first.is_empty());
        drop(body);
        dropped.wait().await;
        router.wait_for_record(RequestRecordStatus::Cancelled).await;
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::ClientCancelled),
        )
        .await;
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await,
            Bytes::from(complete)
        );
        assert_eq!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await,
            first
        );
        upstream.shutdown().await;
    });
}

#[test]
fn non_stream_request_with_actual_sse_registers_streaming_response_artifacts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("actual SSE should complete");
        assert!(!parse_downstream_events(fixture.protocol, &body).is_empty());
        dropped.wait().await;
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Complete,
            ExpectedStreamArtifact::Complete,
        )
        .await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn four_public_protocols_capture_finite_gateway_decode_errors_once() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json".to_string()),
                content_encoding: Some("gzip".to_string()),
                body: b"not-a-gzip-member".to_vec(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let sink = router.install_recording_persisted_sink();

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("gateway decode failure should be a finite response");
            let body: Value =
                serde_json::from_slice(&body).expect("gateway error should be protocol JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_response_error"),
                "{name}"
            );
            wait_for_artifact_success(&router.app_state, 3).await;
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(record.request_id, request_id, "{name}");
            assert_eq!(
                record.actual_response_mode,
                ActualResponseMode::NonStreaming
            );
            assert_eq!(record.downstream_http_status, Some(502));
            assert_eq!(record.visibility, ResponseVisibility::NotVisible);
            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("gateway decode error Artifact metadata should query");
            assert_eq!(artifacts.len(), 4, "{name}");
            assert_eq!(
                artifacts[2].initial_manifest.artifact_kind(),
                cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
            );
            assert_eq!(
                artifacts[2].initial_manifest.failure_code(),
                Some(ArtifactFailureCodeV4::BodyDecodeFailed)
            );
            assert_eq!(
                artifacts[3].initial_manifest.artifact_kind(),
                cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
            );
            assert_eq!(upstream.requests().await.len(), 1, "{name}");
            assert_eq!(sink.contexts.lock().await.len(), 1, "{name}");
            assert_artifact_runtime_released(&router.app_state, &request_id).await;
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn artifact_writer_unavailable_records_four_failures_without_changing_transport() {
    let (name, fixture) = openai_target_fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.app_state.artifact_writer().close_and_drain().await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Artifact failure must not change the successful response body");
        assert!(!body.is_empty());
        let captured = upstream.requests().await;
        assert_upstream(
            name,
            &fixture,
            &captured,
            &fixture.request.upstream_path,
            None,
            &fixture.request.upstream,
            &router.requested_model(),
            &request_id,
        );
        router.wait_for_record(RequestRecordStatus::Success).await;
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("FAILED Artifact manifests should persist with the successful RequestRecord");
        assert_eq!(artifacts.len(), 4);
        assert_eq!(
            artifacts[2].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
        );
        assert_eq!(
            artifacts[3].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
        );
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome()
                == cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
                && artifact.initial_manifest.failure_code()
                    == Some(ArtifactFailureCodeV4::WriterUnavailable)
        }));
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn artifact_writer_unavailable_does_not_change_stream_transport() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.app_state.artifact_writer().close_and_drain().await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Artifact writer failure must not change the SSE response");
        assert_eq!(body, Bytes::from_static(b"data: [DONE]\n\n"));
        dropped.wait().await;
        router.wait_for_record(RequestRecordStatus::Success).await;
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("stream FAILED Artifact manifests should persist");
        assert_eq!(artifacts.len(), 4);
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed
                && artifact.initial_manifest.failure_code()
                    == Some(ArtifactFailureCodeV4::WriterUnavailable)
        }));
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn artifact_capture_failure_does_not_disable_downstream_body_limit() {
    const LIMIT: usize = 1_048_576;
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let crossing = openai_content_event_with_sse_size(
            &fixture.cancellation.first_upstream_event,
            LIMIT + 1,
        );
        let upstream = TestUpstream::spawn(ScriptedReply::Sse {
            events: vec![crossing],
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .replace_proxy_request_config(one_mib_downstream_sse_body_proxy_config())
            .await;
        router.app_state.artifact_writer().close_and_drain().await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let first = timeout(WAIT_TIMEOUT, response.into_body().into_data_stream().next())
            .await
            .expect("hard limit must remain active after capture failure")
            .expect("hard limit must terminate the Body");
        assert!(first.is_err());
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(record.error_code.as_deref(), Some("downstream_send_error"));
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("capture failures should persist independently from the hard-limit result");
        assert_eq!(artifacts.len(), 4);
        assert!(artifacts.iter().all(|artifact| {
            artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed
                && artifact.initial_manifest.failure_code()
                    == Some(ArtifactFailureCodeV4::WriterUnavailable)
        }));
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn non_stream_utility_with_actual_sse_records_four_complete_artifacts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingSse {
            first_event: GoldenEvent {
                event: None,
                data: Value::String("[DONE]".to_string()),
            },
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;

        let response = router
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({"model": router.requested_model(), "input": "hello"}),
                DownstreamAuth::Bearer,
            )
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("actual utility SSE should complete");
        assert_eq!(body, Bytes::from_static(b"data: [DONE]\n\n"));
        dropped.wait().await;
        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.operation, RequestOperation::Embedding);
        assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
        assert_complete_stream_response_artifacts(
            &router.app_state,
            &request_id,
            b"data: [DONE]\n\n",
            &body,
        )
        .await;
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn stream_first_byte_timeout_records_two_empty_partial_artifacts() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::ChunkedSse {
            content_encoding: None,
            chunks: Vec::new(),
            hang_after_chunks: true,
            dropped: Some(Arc::clone(&dropped)),
        })
        .await;
        let mut router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router.replace_proxy_request_config_for_timeout_test(first_byte_timeout_proxy_config());

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;

        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let first = timeout(WAIT_TIMEOUT, response.into_body().into_data_stream().next())
            .await
            .expect("stream first-byte timeout should terminate")
            .expect("stream first-byte timeout should emit one Body error");
        assert!(first.is_err());
        dropped.wait().await;
        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.error_code.as_deref(), Some("upstream_timeout_error"));
        assert_eq!(record.terminal_stage, ExecutionStage::UpstreamResponse);
        assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
        assert_stream_response_facts_with_registered_response_artifacts(
            &router.app_state,
            &request_id,
            200,
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
            ExpectedStreamArtifact::Partial(ArtifactPartialReasonV4::Timeout),
        )
        .await;
        assert!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await
            .is_empty()
        );
        assert!(
            read_artifact_identity(
                &router.app_state,
                &request_id,
                ArtifactKindV4::DownstreamResponse,
            )
            .await
            .is_empty()
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}
