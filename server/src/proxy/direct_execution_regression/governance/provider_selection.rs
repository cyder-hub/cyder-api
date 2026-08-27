use super::*;

#[test]
fn r3_19_invalid_tools_and_unsigned_history_are_precredential_zero_call() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini target fixture");
    for (case_name, request) in [
        (
            "built-in",
            json!({
                "model":"$REQUESTED_MODEL","messages":[{"role":"user","content":"search"}],
                "tools":[{"type":"web_search"}],
                "tool_choice":"required"
            }),
        ),
        (
            "orphan-result",
            json!({
                "model":"$REQUESTED_MODEL","messages":[
                    {"role":"tool","tool_call_id":"orphan","content":"private-tool-marker"}
                ]
            }),
        ),
        (
            "duplicate-call-id",
            json!({
                "model":"$REQUESTED_MODEL","messages":[
                    {"role":"assistant","tool_calls":[
                        {"id":"duplicate","type":"function","function":{"name":"weather","arguments":"{}"}},
                        {"id":"duplicate","type":"function","function":{"name":"time","arguments":"{}"}}
                    ]}
                ]
            }),
        ),
        (
            "mismatched-result",
            json!({
                "model":"$REQUESTED_MODEL","messages":[
                    {"role":"assistant","tool_calls":[
                        {"id":"call-weather","type":"function","function":{"name":"weather","arguments":"{}"}}
                    ]},
                    {"role":"tool","tool_call_id":"call-other","content":"private-tool-marker"}
                ]
            }),
        ),
        (
            "missing-thought-signature",
            json!({
                "model":"$REQUESTED_MODEL","messages":[
                    {"role":"assistant","tool_calls":[
                        {"id":"call-weather","type":"function","function":{"name":"weather","arguments":"{}"}}
                    ]},
                    {"role":"tool","tool_call_id":"call-weather","content":"private-tool-marker"}
                ]
            }),
        ),
    ] {
        let fixture = fixture.clone();
        let runtime_name = format!("r3-19-gemini-tools-zero-call-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("tools rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-tool-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(matches!(
                log.error_code.as_deref(),
                Some("invalid_request_error" | "unsupported_capability_error")
            ));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_invalid_reasoning_controls_are_precredential_zero_call() {
    let fixtures = gemini_target_fixtures();
    for (case_name, protocol, request) in [
        (
            "openai-unknown-effort",
            DownstreamProtocol::Openai,
            json!({"model":"$REQUESTED_MODEL","messages":[{"role":"user","content":"private-reasoning-marker"}],"reasoning_effort":"future"}),
        ),
        (
            "responses-unknown-effort",
            DownstreamProtocol::Responses,
            json!({"model":"$REQUESTED_MODEL","input":"private-reasoning-marker","reasoning":{"effort":"future"}}),
        ),
        (
            "anthropic-zero-budget",
            DownstreamProtocol::Anthropic,
            json!({"model":"$REQUESTED_MODEL","max_tokens":64,"messages":[{"role":"user","content":"private-reasoning-marker"}],"thinking":{"type":"enabled","budget_tokens":0}}),
        ),
        (
            "anthropic-negative-budget",
            DownstreamProtocol::Anthropic,
            json!({"model":"$REQUESTED_MODEL","max_tokens":64,"messages":[{"role":"user","content":"private-reasoning-marker"}],"thinking":{"type":"enabled","budget_tokens":-1}}),
        ),
        (
            "anthropic-budget-overflow",
            DownstreamProtocol::Anthropic,
            json!({"model":"$REQUESTED_MODEL","max_tokens":64,"messages":[{"role":"user","content":"private-reasoning-marker"}],"thinking":{"type":"enabled","budget_tokens":4294967296_u64}}),
        ),
        (
            "anthropic-budget-effort-conflict",
            DownstreamProtocol::Anthropic,
            json!({"model":"$REQUESTED_MODEL","max_tokens":64,"messages":[{"role":"user","content":"private-reasoning-marker"}],"thinking":{"type":"enabled","budget_tokens":1024},"output_config":{"effort":"high"}}),
        ),
    ] {
        let fixture = fixtures
            .iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .map(|(_, fixture)| fixture.clone())
            .expect("Gemini target fixture for invalid reasoning case");
        let runtime_name = format!("r3-19-gemini-reasoning-zero-call-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("reasoning rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-reasoning-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(matches!(
                log.error_code.as_deref(),
                Some("invalid_request_error" | "unsupported_capability_error")
            ));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_invalid_multimodal_inputs_are_precredential_zero_call() {
    let fixtures = gemini_target_fixtures();
    for (case_name, protocol, request) in [
        (
            "remote-image",
            DownstreamProtocol::Openai,
            json!({"model":"$REQUESTED_MODEL","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":"https://private.invalid/gemini-media-private-marker.png"}}
            ]}]}),
        ),
        (
            "provider-file-id",
            DownstreamProtocol::Responses,
            json!({"model":"$REQUESTED_MODEL","input":[{"role":"user","content":[
                {"type":"input_file","filename":"report.pdf","file_id":"gemini-media-private-marker"}
            ]}]}),
        ),
        (
            "video",
            DownstreamProtocol::Responses,
            json!({"model":"$REQUESTED_MODEL","input":[{"role":"user","content":[
                {"type":"input_video","video_url":"https://private.invalid/gemini-media-private-marker.mp4"}
            ]}]}),
        ),
        (
            "bad-base64-padding",
            DownstreamProtocol::Openai,
            json!({"model":"$REQUESTED_MODEL","messages":[{"role":"user","content":[
                {"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ="}}
            ]}]}),
        ),
        (
            "assistant-role",
            DownstreamProtocol::Anthropic,
            json!({"model":"$REQUESTED_MODEL","max_tokens":64,"messages":[{"role":"assistant","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}
            ]}]}),
        ),
    ] {
        let fixture = fixtures
            .iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .map(|(_, fixture)| fixture.clone())
            .expect("Gemini target fixture for invalid multimodal case");
        let runtime_name = format!("r3-19-gemini-multimodal-zero-call-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains("gemini-media-private-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains("gemini-media-private-marker")
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_invalid_structured_outputs_are_precredential_zero_call() {
    let target = gemini_target_golden();
    let fixtures = gemini_target_fixtures();
    let mut cases = target
        .requests
        .into_iter()
        .map(|request_case| {
            let rejection = request_case
                .advanced
                .into_iter()
                .find(|advanced| advanced.capability == GeminiFixtureCapability::StructuredOutput)
                .expect("structured output fixture rejection")
                .rejection_request;
            ("fixture-reject", request_case.downstream, rejection)
        })
        .collect::<Vec<_>>();
    cases.extend([
        (
            "schema-array",
            DownstreamProtocol::Openai,
            json!({"model":"$REQUESTED_MODEL","messages":[{"role":"user","content":"private-structured-marker"}],
                "response_format":{"type":"json_schema","json_schema":{
                    "name":"answer","schema":[],"strict":true
                }}}),
        ),
        (
            "unknown-outer-metadata",
            DownstreamProtocol::Responses,
            json!({"model":"$REQUESTED_MODEL","input":"private-structured-marker","text":{"format":{
                "type":"json_schema","name":"answer","schema":{"type":"object"},
                "strict":true,"future":"private-structured-marker"
            }}}),
        ),
    ]);

    for (case_name, protocol, request) in cases {
        let fixture = fixtures
            .iter()
            .find(|(_, fixture)| fixture.protocol == protocol)
            .map(|(_, fixture)| fixture.clone())
            .expect("Gemini target fixture for invalid structured output case");
        let runtime_name = format!("r3-19-gemini-structured-zero-call-{protocol:?}-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"candidates":[{"index":0,"finishReason":"STOP"}]}),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(
                response.status(),
                StatusCode::BAD_REQUEST,
                "{protocol:?}/{case_name}"
            );
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured output rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-structured-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(
                upstream.requests().await.is_empty(),
                "{protocol:?}/{case_name}"
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains("private-structured-marker")
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_count_tokens_invalid_shapes_and_incompatible_source_are_precredential_zero_call() {
    let gemini_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("Gemini fixture");
    for (case_name, invalid_body) in [
        (
            "both",
            json!({
                "contents": [{"parts": [{"text": "private-both"}]}],
                "generateContentRequest": {"contents": [{"parts": [{"text": "private-both"}]}]}
            }),
        ),
        ("none", json!({"private": "none"})),
        ("contents-type", json!({"contents": "private-type"})),
        ("empty-contents", json!({"contents": []})),
        (
            "nested-model",
            json!({
                "generateContentRequest": {
                    "model": "models/private-conflict",
                    "contents": [{"parts": [{"text": "count"}]}]
                }
            }),
        ),
    ] {
        let fixture = gemini_fixture.clone();
        let runtime_name = format!("r3-19-count-tokens-invalid-{case_name}");
        run_case(&runtime_name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"totalTokens": 1})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let uri = format!(
                "/gemini/v1beta/models/{}:countTokens?key={}",
                router.requested_model(),
                router.downstream_key
            );

            let response = router
                .send_raw_post(uri, invalid_body, DownstreamAuth::Bearer)
                .await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid CountTokens response should read");
            assert!(!String::from_utf8_lossy(&body).contains("private"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }

    let openai_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("OpenAI fixture");
    run_case(
        "r3-19-count-tokens-incompatible-source",
        move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"totalTokens": 1})).await;
            let router = RouterFixture::new(context, &openai_fixture, &upstream.base_url).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();
            let uri = format!(
                "/gemini/models/{}:countTokens?key={}",
                router.requested_model(),
                router.downstream_key
            );

            let response = router
                .send_raw_post(
                    uri,
                    json!({"contents": [{"parts": [{"text": "count"}]}]}),
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("unsupported_capability_error")
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn cross_protocol_shape_failure_is_rejected_before_credential_or_upstream_use() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "responses")
        .expect("responses fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let persisted_sink = router.install_recording_persisted_sink();
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(
                &fixture,
                false,
                &json!({"model": "$REQUESTED_MODEL", "input": 42}),
            )
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("transform rejection response should read");
        let body: Value = serde_json::from_slice(&body).expect("response should be JSON");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("invalid_request_error")
        );
        assert_eq!(
            router.app_state.secret_encryption().decrypt_call_count(),
            0,
            "request transform must precede provider credential decryption"
        );
        assert!(upstream.requests().await.is_empty());
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
        assert_single_persisted_terminal_fact(
            &persisted_sink,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn registered_request_conflicts_are_rejected_before_credential_or_upstream_use() {
    for (name, fixture) in fixtures().into_iter().filter(|(name, _)| *name == "gemini") {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let source_id = router
                .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Openai)
                .await;
            let mut request = fixture.request.downstream.clone();
            request.as_object_mut().unwrap().insert(
                "generationConfig".to_string(),
                json!({"thinkingConfig": {"thinkingBudget": 1024}}),
            );
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}: conflict registry must run before credential decryption"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            router
                .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
                .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn acl_rejection_precedes_model_kind_and_invalid_provider_base_url_preflight() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new_with_default_action_identity_and_kind(
            context,
            &fixture,
            &upstream.base_url,
            Action::Deny,
            "acl-kind-provider",
            "ACL Kind Provider",
            "acl-kind-model",
            ModelKind::Embedding,
        )
        .await;
        crate::database::provider::UpstreamSourceRepository::update(
            &router.app_state.database(),
            router.source_id,
            router.provider_id,
            &UpdateUpstreamSourceData {
                base_url: Some("http://user:secret@127.0.0.1:1/v1".to_string()),
                use_proxy: None,
                is_enabled: None,
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("legacy invalid base URL should be seeded directly");
        router
            .app_state
            .catalog()
            .invalidate_provider(router.provider_id, Some(&router.provider_key))
            .await
            .expect("provider cache should invalidate");
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("ACL rejection response should be readable");
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("ACL rejection should persist one RequestRecord");
        assert_eq!(record.error_code.as_deref(), Some("permission_error"));
        assert_eq!(record.terminal_stage, ExecutionStage::Governance);
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.source_id, None);
        assert!(record.source_base_url.is_none());
        assert!(record.provider_key_id.is_none());
        assert!(record.upstream_request_url.is_none());
        assert!(
            record
                .error_summary
                .as_deref()
                .is_some_and(|message| message.contains("Access denied"))
        );
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("ACL rejection diagnostics should persist");
        assert_eq!(diagnostics.events.len(), 1);
        assert_eq!(diagnostics.events[0].sequence, 1);
        assert_eq!(diagnostics.events[0].kind, "ACL_DENIED");
        assert_eq!(diagnostics.acls.len(), 1);
        assert!(!diagnostics.acls[0].allowed);
        assert_eq!(diagnostics.acls[0].decision_origin, "DEFAULT");
        assert_eq!(diagnostics.acls[0].effect, "DENY");
        assert_eq!(diagnostics.acls[0].rule_id, None);
        assert_eq!(diagnostics.acls[0].rule_scope, None);
        assert!(diagnostics.sources.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn capability_rejection_records_acl_but_does_not_run_source_selection() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        crate::database::provider::UpstreamSourceRepository::update(
            &router.app_state.database(),
            router.source_id,
            router.provider_id,
            &UpdateUpstreamSourceData {
                base_url: None,
                use_proxy: None,
                is_enabled: Some(false),
                is_default: None,
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("Source should be disabled for the ordering proof");
        router
            .app_state
            .catalog()
            .invalidate_provider(router.provider_id, Some(&router.provider_key))
            .await
            .expect("provider cache should invalidate");

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("capability rejection response should be readable");
        let body: Value = serde_json::from_slice(&body)
            .expect("capability rejection should use the protocol envelope");
        assert_eq!(
            downstream_error_code(&body, fixture.protocol),
            Some("unsupported_capability_error")
        );
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("capability rejection should persist one RequestRecord");
        assert_eq!(record.terminal_stage, ExecutionStage::Capability);
        assert_eq!(
            record.error_code.as_deref(),
            Some("unsupported_capability_error")
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert!(record.source_id.is_none());

        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("capability rejection diagnostics should persist");
        assert_eq!(diagnostics.events.len(), 1);
        assert_eq!(diagnostics.events[0].kind, "ACL_ALLOWED");
        assert_eq!(diagnostics.acls.len(), 1);
        assert!(diagnostics.acls[0].allowed);
        assert!(diagnostics.sources.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn typed_acl_denial_is_protocol_stable_and_never_selects_a_source() {
    for (name, fixture) in fixtures() {
        let case_name = format!("typed-acl-denial-{name}");
        run_case(&case_name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new_with_default_action(
                context,
                &fixture,
                &upstream.base_url,
                Action::Deny,
            )
            .await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{name}");
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("ACL denial response should be readable");
            let body: Value = serde_json::from_slice(&body)
                .expect("ACL denial should use the downstream protocol envelope");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("permission_error"),
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("ACL denial should persist one RequestRecord");
            assert_eq!(record.provider_id, Some(router.provider_id), "{name}");
            assert_eq!(record.model_id, Some(router.model_id), "{name}");
            assert!(record.source_id.is_none(), "{name}");
            assert_eq!(record.terminal_stage, ExecutionStage::Governance, "{name}");

            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("ACL denial diagnostics should persist");
            assert_eq!(diagnostics.events.len(), 1, "{name}");
            assert_eq!(diagnostics.events[0].kind, "ACL_DENIED", "{name}");
            assert_eq!(diagnostics.acls.len(), 1, "{name}");
            assert!(!diagnostics.acls[0].allowed, "{name}");
            assert!(diagnostics.sources.is_empty(), "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn invalid_final_profile_patch_is_rejected_before_credential_for_all_downstreams() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            const INVALID_PATCH_VALUE: &str = "invalid-final-profile-secret-marker";
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let target = if matches!(&fixture.profile_type, UpstreamProfileType::Gemini) {
                "/contents"
            } else {
                "/messages"
            };
            router
                .app_state
                .admin()
                .request_patch
                .create_source_variant(
                    router.source_id,
                    RequestPatchVariantInput {
                        source_id: router.source_id,
                        model_id: None,
                        suffix: None,
                        enabled: true,
                        expose_in_models: false,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Body,
                            target: target.to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!(INVALID_PATCH_VALUE))),
                            description: Some("final Profile validation regression".to_string()),
                        }],
                    },
                )
                .await
                .expect("shape-changing Patch should be valid before Profile materialization");
            router
                .app_state
                .catalog()
                .invalidate_models_catalog()
                .await
                .expect("Patch catalog should invalidate");
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(
                response.status(),
                StatusCode::INTERNAL_SERVER_ERROR,
                "{name}"
            );
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("final Profile rejection response should read");
            let response_body: Value = serde_json::from_slice(&response_body)
                .expect("final Profile rejection should use the protocol error envelope");
            assert!(
                !response_body.to_string().contains(INVALID_PATCH_VALUE),
                "{name}: rejected Patch values must not leak downstream"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}: final Profile validation must precede credential decryption"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_summary.as_deref(),
                downstream_error_message(&response_body)
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(target)
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(INVALID_PATCH_VALUE),
                "{name}"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn invalid_embeddings_requests_are_rejected_before_credentials_and_network() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for (profile_type, invalid_request) in [
        (
            UpstreamProfileType::Openai,
            json!({
                "input": "hello",
                "encoding_format": "private-payload-marker"
            }),
        ),
        (
            UpstreamProfileType::OpenaiCompatible,
            json!({"input": [1, "private-payload-marker"]}),
        ),
        (
            UpstreamProfileType::GeminiOpenai,
            json!({
                "input": "hello",
                "private-payload-marker": {"secret": true}
            }),
        ),
    ] {
        let case_name = format!("invalid-embeddings-{profile_type:?}");
        let fixture = fixture.clone();
        run_case(&case_name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Embedding,
            )
            .await;
            if profile_type != UpstreamProfileType::Openai {
                router
                    .replace_default_openai_profile_in_place(&upstream.base_url, profile_type)
                    .await;
            }
            let mut invalid_request = invalid_request;
            invalid_request["model"] = json!(router.requested_model());
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send_raw_post(
                    "/openai/v1/embeddings".to_string(),
                    invalid_request,
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(
                response.status(),
                StatusCode::BAD_REQUEST,
                "{profile_type:?}"
            );
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("embeddings rejection should be readable");
            assert!(!String::from_utf8_lossy(&response_body).contains("private-payload-marker"));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.error_code.as_deref(), Some("invalid_request_error"));
            upstream.shutdown().await;
        });
    }
}

#[test]
fn rerank_requires_an_enabled_compatible_source_before_credential_decryption() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for profile_type in [
        UpstreamProfileType::Openai,
        UpstreamProfileType::GeminiOpenai,
        UpstreamProfileType::OpenaiCompatible,
    ] {
        let case_name = format!("rerank-profile-guard-{profile_type:?}");
        let fixture = fixture.clone();
        run_case(&case_name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Rerank,
            )
            .await;
            if profile_type != UpstreamProfileType::Openai {
                router
                    .replace_default_openai_profile_in_place(&upstream.base_url, profile_type)
                    .await;
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send_raw_post(
                    "/openai/v1/rerank".to_string(),
                    json!({
                        "model": router.requested_model(),
                        "query": "hello",
                        "documents": ["world"]
                    }),
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(
                response.status(),
                StatusCode::BAD_REQUEST,
                "{profile_type:?}"
            );
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("unsupported_capability_error")
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstreams_reject_unportable_media_before_credentials() {
    const PRIVATE_MARKER: &str = "multimodal-private-marker";
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.profile_type != UpstreamProfileType::Openai {
                router
                    .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Openai)
                    .await;
            }
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["messages"] = json!([{
                        "role":"user",
                        "content":[{"type":"image_url","image_url":{"url":format!("data:image/png;base64,{PRIVATE_MARKER}")}}]
                    }]);
                }
                DownstreamProtocol::Responses => {
                    request["input"] = json!([{
                        "type":"message",
                        "role":"user",
                        "content":[{"type":"input_file","filename":"remote.pdf","file_url":format!("https://files.example.com/{PRIVATE_MARKER}.pdf")}]
                    }]);
                }
                DownstreamProtocol::Anthropic => {
                    request["messages"] = json!([{
                        "role":"user",
                        "content":[{"type":"document","source":{"type":"file","file_id":PRIVATE_MARKER}}]
                    }]);
                }
                DownstreamProtocol::Gemini => {
                    request["contents"] = json!([{
                        "role":"user",
                        "parts":[{"fileData":{"mimeType":"application/pdf","fileUri":format!("https://generativelanguage.googleapis.com/v1beta/files/{PRIVATE_MARKER}")}}]
                    }]);
                }
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("multimodal rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&response_body).contains(PRIVATE_MARKER),
                "{name}: payload must not be disclosed"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}: reject before credentials"
            );
            assert!(
                upstream.requests().await.is_empty(),
                "{name}: reject before network"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn forced_nonportable_cross_wire_tools_reject_before_credentials() {
    const PRIVATE_MARKER: &str = "tool-private-marker";
    for (name, fixture) in fixtures()
        .into_iter()
        .filter(|(_, fixture)| fixture.protocol != DownstreamProtocol::Openai)
    {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.profile_type != UpstreamProfileType::Openai {
                router
                    .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Openai)
                    .await;
            }
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Responses => {
                    request["tools"] =
                        json!([{"type":"web_search_preview","marker":PRIVATE_MARKER}]);
                    request["tool_choice"] = json!("required");
                }
                DownstreamProtocol::Anthropic => {
                    request["tools"] = json!([{
                        "type":"web_search_20250305","name":"search","marker":PRIVATE_MARKER
                    }]);
                    request["tool_choice"] = json!({"type":"any"});
                }
                DownstreamProtocol::Gemini => {
                    request["tools"] = json!([{"googleSearch":{"marker":PRIVATE_MARKER}}]);
                    request["toolConfig"] = json!({"functionCallingConfig":{"mode":"ANY"}});
                }
                DownstreamProtocol::Openai => unreachable!(),
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("tool rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&body).contains(PRIVATE_MARKER),
                "{name}"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}"
            );
            assert!(upstream.requests().await.is_empty(), "{name}");
            upstream.shutdown().await;
        });
    }
}

#[test]
fn all_public_downstreams_reject_unrepresentable_structured_outputs_before_credentials() {
    const PRIVATE_MARKER: &str = "structured-private-marker";
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, json!({"should_not":"be called"})).await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if fixture.profile_type != UpstreamProfileType::Openai {
                router
                    .replace_default_source_profile(&upstream.base_url, UpstreamProfileType::Openai)
                    .await;
            }
            let mut request = fixture.request.downstream.clone();
            match fixture.protocol {
                DownstreamProtocol::Openai => {
                    request["response_format"] = json!({"type":"grammar","grammar":PRIVATE_MARKER});
                }
                DownstreamProtocol::Responses => {
                    request["text"] = json!({"format":{
                        "type":"grammar",
                        "grammar":PRIVATE_MARKER
                    }});
                }
                DownstreamProtocol::Anthropic => {
                    request["output_config"] = json!({"format":{
                        "type":"grammar",
                        "grammar":PRIVATE_MARKER
                    }});
                }
                DownstreamProtocol::Gemini => {
                    request["generationConfig"] = json!({
                        "responseMimeType":"text/x.enum",
                        "responseSchema":{"description":PRIVATE_MARKER}
                    });
                }
            }
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("structured rejection should be readable");
            assert!(
                !String::from_utf8_lossy(&response_body).contains(PRIVATE_MARKER),
                "{name}: structured payload must not be disclosed"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{name}: reject before credentials"
            );
            assert!(
                upstream.requests().await.is_empty(),
                "{name}: reject before network"
            );
            upstream.shutdown().await;
        });
    }
}

#[test]
fn direct_execution_regression_credential_requests_never_follow_redirects() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let redirect_target = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: json!({"captured": true}),
            })
            .await;
            let location = format!(
                "{}/credential-capture?evidence=raw",
                redirect_target.base_url
            );
            let upstream = TestUpstream::spawn(ScriptedReply::Redirect {
                status: StatusCode::TEMPORARY_REDIRECT,
                location: location.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_GATEWAY, "{name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("redirect error response should read");
            let body: Value =
                serde_json::from_slice(&body).expect("redirect error response should be json");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some("upstream_unexpected_status_error")
            );
            assert_eq!(body["upstream_error"]["status"], 307);
            assert_eq!(body["upstream_error"]["body_text"], "redirect");
            assert_eq!(body["upstream_error"]["content_type"], Value::Null);
            assert_eq!(upstream.requests().await.len(), 1, "{name}");
            assert!(
                redirect_target.requests().await.is_empty(),
                "{name}: redirect target must never receive credentials or request body"
            );

            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_http_status, Some(307), "{name}");
            assert_eq!(
                log.error_code.as_deref(),
                Some("upstream_unexpected_status_error"),
                "{name}"
            );

            upstream.shutdown().await;
            redirect_target.shutdown().await;
        });
    }
}
