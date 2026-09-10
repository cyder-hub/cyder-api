use super::*;

#[test]
fn r3_19_valid_reasoning_model_capability_error_is_one_upstream_call() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini target fixture");
    run_case(
        "r3-19-gemini-reasoning-provider-reject",
        move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::BAD_REQUEST,
                content_type: Some("application/json".to_string()),
                content_encoding: None,
                body:
                    br#"{"error":{"code":400,"message":"thinking is not supported by this model"}}"#
                        .to_vec(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

            let response = router
                .send(
                    &fixture,
                    false,
                    &json!({
                        "model":"$REQUESTED_MODEL",
                        "messages":[{"role":"user","content":"reason"}],
                        "reasoning_effort":"high"
                    }),
                )
                .await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("provider capability error should read");
            assert_eq!(upstream.requests().await.len(), 1);
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(log.upstream_http_status, Some(400));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn model_resolution_preserves_logical_miss_and_direct_capability_error_codes() {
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
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        for (requested_model, expected_code, expected_stage) in [
            (
                "gpt-4o",
                "unsupported_capability_error",
                ExecutionStage::Capability,
            ),
            (
                "missing-provider/gpt-4o",
                "unsupported_capability_error",
                ExecutionStage::Capability,
            ),
        ] {
            let mut request_body = fixture.request.downstream.clone();
            request_body
                .as_object_mut()
                .expect("OpenAI request fixture should be an object")
                .insert("model".to_string(), json!(requested_model));

            let response = router.send(&fixture, false, &request_body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("model resolution response body should read");
            let body: Value =
                serde_json::from_slice(&body).expect("model resolution response should be JSON");
            assert_eq!(
                downstream_error_code(&body, fixture.protocol),
                Some(expected_code),
                "{requested_model}"
            );
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("authenticated model resolution failure should persist RequestRecord");
            assert_eq!(record.error_code.as_deref(), Some(expected_code));
            assert_eq!(record.terminal_stage, expected_stage);
            assert_eq!(
                record.requested_model_name.as_deref(),
                Some(requested_model)
            );
            assert!(record.provider_id.is_none());
            assert!(record.model_id.is_none());
            assert!(record.source_id.is_none());
            assert!(record.provider_key_id.is_none());
            assert!(record.upstream_request_target.is_none());
        }

        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn tool_request_is_not_rejected_by_model_capability_flags() {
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
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let mut body = fixture.request.downstream.clone();
        body.as_object_mut().unwrap().insert(
            "tools".to_string(),
            json!([{"type":"function","function":{"name":"probe"}}]),
        );

        let response = router.send(&fixture, false, &body).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert!(router.app_state.secret_encryption().decrypt_call_count() > 0);
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}

#[test]
fn direct_execution_openai_utility_exact_source_issues_one_call() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: json!({
                "object": "list",
                "data": [],
                "model": UPSTREAM_MODEL,
                "usage": {"prompt_tokens": 1, "total_tokens": 1}
            }),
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
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("utility response should be consumed");
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/embeddings");
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn direct_disabled_openai_utility_fails_before_credentials_and_upstream() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(
        &format!("{name}-direct-disabled-utility"),
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({
                    "object": "list",
                    "data": [],
                    "model": UPSTREAM_MODEL,
                    "usage": {"prompt_tokens": 1, "total_tokens": 1}
                }),
            )
            .await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Embedding,
            )
            .await;
            router
                .update_model_runtime_fields(None, None, Some(false))
                .await
                .expect("utility direct-access close should publish");
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send_raw_post(
                    "/openai/v1/embeddings".to_string(),
                    json!({"model": router.requested_model(), "input": "hello"}),
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("direct-disabled utility response should be consumed");
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn ollama_openai_compatible_recipe_targets_v1_embeddings_once() {
    let fixture = ollama_openai_compatible_fixture();
    run_case(
        "ollama-openai-compatible-embeddings",
        move |context| async move {
            let upstream_response = json!({
                "object": "list",
                "data": [{
                    "object": "embedding",
                    "index": 0,
                    "embedding": [0.1, 0.2, 0.3]
                }],
                "model": UPSTREAM_MODEL,
                "usage": {"prompt_tokens": 6, "total_tokens": 6}
            });
            let upstream =
                TestUpstream::spawn_json(StatusCode::OK, upstream_response.clone()).await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Embedding,
            )
            .await;
            router.replace_provider_secret("ollama-local").await;
            router
                .update_source_operation(UpdateUpstreamSourceData {
                    embeddings_enabled: Some(true),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                })
                .await;

            let request = json!({
                "model": router.requested_model(),
                "input": ["hello", "world"],
                "encoding_format": "float"
            });
            let response = router
                .send_raw_post(
                    "/openai/v1/embeddings".to_string(),
                    request.clone(),
                    DownstreamAuth::Bearer,
                )
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("OpenAI-compatible Embeddings response should be readable");
            let actual: Value = serde_json::from_slice(&response_body)
                .expect("OpenAI-compatible Embeddings response should be JSON");
            assert_eq!(actual, upstream_response);

            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1);
            assert_eq!(captured[0].method, Method::POST);
            assert_eq!(captured[0].path, "/v1/embeddings");
            assert_eq!(
                captured[0].headers.get_all("authorization").iter().count(),
                1
            );
            assert_eq!(
                captured[0]
                    .headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok()),
                Some("Bearer ollama-local")
            );
            let upstream_body: Value = serde_json::from_slice(&captured[0].body)
                .expect("OpenAI-compatible Embeddings request should be JSON");
            assert_eq!(upstream_body["model"], UPSTREAM_MODEL);
            assert_eq!(upstream_body["input"], request["input"]);
            assert_eq!(upstream_body["encoding_format"], "float");

            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.upstream_protocol, Some(UpstreamProtocol::Openai));
            assert_eq!(
                log.source_profile_type,
                Some(UpstreamProfileType::OpenaiCompatible)
            );
            assert_eq!(log.model_kind, Some(ModelKind::Embedding));
            let serialized_log =
                serde_json::to_string(&log).expect("embedding log should serialize");
            assert!(!serialized_log.contains("ollama-local"));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn embeddings_execute_once_for_each_openai_wire_profile_and_preserve_the_response() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    for profile_type in [
        UpstreamProfileType::Openai,
        UpstreamProfileType::OpenaiCompatible,
        UpstreamProfileType::GeminiOpenai,
    ] {
        let case_name = format!("embeddings-profile-{profile_type:?}");
        let fixture = fixture.clone();
        run_case(&case_name, move |context| async move {
            let upstream_response =
                br#"{ "object":"list", "data":[], "usage":{"prompt_tokens":6,"total_tokens":6} }"#
                    .to_vec();
            let upstream = TestUpstream::spawn(ScriptedReply::Raw {
                status: StatusCode::OK,
                content_type: Some("application/json; charset=utf-8".to_string()),
                content_encoding: None,
                body: upstream_response.clone(),
            })
            .await;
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
            router
                .update_source_operation(UpdateUpstreamSourceData {
                    embeddings_enabled: Some(true),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                })
                .await;
            let request = match profile_type {
                UpstreamProfileType::Openai => json!({
                    "model": router.requested_model(),
                    "input": [[1, 2], [3, 4]],
                    "encoding_format": "base64",
                    "dimensions": 256,
                    "user": "direct-regression",
                    "future_extension": {"preserve": true}
                }),
                UpstreamProfileType::OpenaiCompatible => json!({
                    "model": router.requested_model(),
                    "input": ["hello", "world"],
                    "encoding_format": {"vendor": "private"},
                    "dimensions": "provider-default",
                    "vendor_extension": [1, 2, 3]
                }),
                UpstreamProfileType::GeminiOpenai => json!({
                    "model": router.requested_model(),
                    "input": "hello"
                }),
                _ => unreachable!("the test enumerates OpenAI-wire Profiles"),
            };

            let response = router
                .send_raw_post(
                    "/openai/v1/embeddings".to_string(),
                    request.clone(),
                    DownstreamAuth::Bearer,
                )
                .await;

            assert_eq!(response.status(), StatusCode::OK, "{profile_type:?}");
            assert_eq!(
                response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("application/json; charset=utf-8")
            );
            let downstream_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("embeddings response should be readable");
            wait_for_artifact_success(&router.app_state, 4).await;
            assert_eq!(downstream_body.as_ref(), upstream_response.as_slice());

            let requests = upstream.requests().await;
            assert_eq!(requests.len(), 1, "{profile_type:?}");
            assert_eq!(requests[0].method, Method::POST);
            assert_eq!(requests[0].path, "/v1/embeddings");
            let upstream_body: Value = serde_json::from_slice(&requests[0].body)
                .expect("embeddings upstream request should be JSON");
            assert_eq!(upstream_body["model"], UPSTREAM_MODEL);
            for (field, value) in request
                .as_object()
                .expect("test request should be an object")
            {
                if field != "model" {
                    assert_eq!(upstream_body.get(field), Some(value), "{field}");
                }
            }

            let log = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(log.model_kind, Some(ModelKind::Embedding));
            assert_eq!(log.source_profile_type, Some(profile_type));
            let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                log.internal_record_id(),
            )
            .await
            .expect("Embedding UsageFact should load")
            .expect("a dispatched Embedding call must retain one UsageFact");
            assert_eq!(fact.finality(), UsageFinality::Final);
            assert_eq!(
                fact.completeness(),
                cyder_domain::usage::UsageCompleteness::Complete
            );
            assert_eq!(
                fact.meters().get(UsageMeter::TokenUncachedInput),
                UsageValue::known(6, UsageEvidenceSource::ProviderReported).unwrap()
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn embeddings_upstream_errors_are_single_call_and_release_the_lease() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("embeddings-upstream-error", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Raw {
            status: StatusCode::TOO_MANY_REQUESTS,
            content_type: Some("application/json".to_string()),
            content_encoding: None,
            body: br#"{"error":{"message":"embedding rate limit"}}"#.to_vec(),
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

        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("embeddings error response should be readable");
        assert_eq!(upstream.requests().await.len(), 1);
        let log = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(log.upstream_http_status, Some(429));
        let fact = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            log.internal_record_id(),
        )
        .await
        .expect("failed Embedding UsageFact should load")
        .expect("a dispatched failed Embedding call must retain one UsageFact");
        assert_eq!(fact.finality(), UsageFinality::Final);
        assert_eq!(
            fact.completeness(),
            cyder_domain::usage::UsageCompleteness::Partial
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn incompatible_utility_targets_are_rejected_before_any_upstream_call() {
    let openai_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    let gemini_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("gemini fixture");

    run_case("utility-zero-upstream", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: json!({"unexpected": true}),
        })
        .await;

        let gemini_target =
            RouterFixture::new(context.clone(), &gemini_fixture, &upstream.base_url).await;
        for (path, body) in [
            (
                "/openai/v1/embeddings",
                json!({"model": gemini_target.requested_model(), "input": "hello"}),
            ),
            (
                "/openai/v1/rerank",
                json!({
                    "model": gemini_target.requested_model(),
                    "query": "hello",
                    "documents": ["world"]
                }),
            ),
        ] {
            let response = gemini_target
                .send_raw_post(path.to_string(), body, DownstreamAuth::Bearer)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        }

        let openai_target = RouterFixture::new(context, &openai_fixture, &upstream.base_url).await;
        let count_tokens_uri = format!(
            "/gemini/v1/models/{}:countTokens?key={}",
            openai_target.requested_model(),
            openai_target.downstream_key
        );
        let response = openai_target
            .send_raw_post(
                count_tokens_uri,
                json!({"contents": [{"parts": [{"text": "hello"}]}]}),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        assert!(
            upstream.requests().await.is_empty(),
            "incompatible utilities must fail before HTTP send"
        );
        upstream.shutdown().await;
    });
}

#[test]
fn openai_wire_chat_uses_the_frozen_source_operation_path_and_bearer_auth() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .update_source_operation(UpdateUpstreamSourceData {
                chat_completions_path_override: Some(Some("custom/chat/".to_string())),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let requests = upstream.requests().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/v1/custom/chat");
        assert_eq!(
            requests[0]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer provider-baseline-secret")
        );
        assert!(!requests[0].headers.contains_key("x-api-key"));
        assert!(!requests[0].headers.contains_key("x-goog-api-key"));
        upstream.shutdown().await;
    });
}

#[test]
fn disabled_or_invalid_source_operation_fails_before_decryption_and_upstream_access() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;

        let disabled = RouterFixture::new(context.clone(), &fixture, &upstream.base_url).await;
        disabled
            .update_source_operation(UpdateUpstreamSourceData {
                chat_completions_enabled: Some(false),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        disabled
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let response = disabled
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let disabled_request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("disabled Source operation response should read");
        assert_eq!(
            disabled.app_state.secret_encryption().decrypt_call_count(),
            0
        );
        disabled.app_state.flush_request_records().await;
        let disabled_record = RequestRecordRepository::get_by_request_id(
            &disabled.app_state.database(),
            &disabled_request_id,
        )
        .await
        .expect("disabled Source operation should persist RequestRecord");
        assert_eq!(disabled_record.terminal_stage, ExecutionStage::Capability);
        assert!(disabled_record.provider_key_id.is_none());
        assert!(disabled_record.upstream_request_target.is_none());

        let invalid = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        invalid
            .update_source_operation_unchecked_for_test(UpdateUpstreamSourceData {
                chat_completions_path_override: Some(Some("../chat".to_string())),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        invalid
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let response = invalid
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let invalid_request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("invalid Source operation response should read");
        assert_eq!(
            invalid.app_state.secret_encryption().decrypt_call_count(),
            0
        );
        invalid.app_state.flush_request_records().await;
        let invalid_record = RequestRecordRepository::get_by_request_id(
            &invalid.app_state.database(),
            &invalid_request_id,
        )
        .await
        .expect("invalid Source operation should persist RequestRecord");
        assert_eq!(invalid_record.terminal_stage, ExecutionStage::Capability);
        assert_eq!(invalid_record.error_code.as_deref(), Some("server_error"));
        assert!(invalid_record.provider_id.is_none());
        assert!(invalid_record.model_id.is_none());
        assert!(invalid_record.source_id.is_none());
        assert!(invalid_record.provider_key_id.is_none());
        assert!(invalid_record.upstream_request_target.is_none());

        assert!(
            upstream.requests().await.is_empty(),
            "invalid Source operation state must fail before HTTP send"
        );
        upstream.shutdown().await;
    });
}

#[test]
fn utility_model_kind_mismatch_is_rejected_before_decryption_and_upstream_access() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("utility-model-kind", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();

        for (path, body) in [
            (
                "/openai/v1/embeddings",
                json!({"model": router.requested_model(), "input": "hello"}),
            ),
            (
                "/openai/v1/rerank",
                json!({
                    "model": router.requested_model(),
                    "query": "hello",
                    "documents": ["world"]
                }),
            ),
        ] {
            let response = router
                .send_raw_post(path.to_string(), body, DownstreamAuth::Bearer)
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        }

        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn utility_operation_and_profile_guards_run_after_kind_but_before_decryption() {
    let openai_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    let gemini_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("gemini fixture");
    run_case("utility-static-guards", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;

        let disabled_embedding = RouterFixture::new_with_model_kind(
            context.clone(),
            &openai_fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        disabled_embedding
            .update_source_operation(UpdateUpstreamSourceData {
                embeddings_enabled: Some(false),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        disabled_embedding
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let response = disabled_embedding
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({"model": disabled_embedding.requested_model(), "input": "hello"}),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            disabled_embedding
                .app_state
                .secret_encryption()
                .decrypt_call_count(),
            0
        );

        let unsupported_rerank = RouterFixture::new_with_model_kind(
            context.clone(),
            &openai_fixture,
            &upstream.base_url,
            ModelKind::Rerank,
        )
        .await;
        unsupported_rerank
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let response = unsupported_rerank
            .send_raw_post(
                "/openai/v1/rerank".to_string(),
                json!({
                    "model": unsupported_rerank.requested_model(),
                    "query": "hello",
                    "documents": ["world"]
                }),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            unsupported_rerank
                .app_state
                .secret_encryption()
                .decrypt_call_count(),
            0
        );

        let wrong_profile = RouterFixture::new_with_model_kind(
            context,
            &gemini_fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        wrong_profile
            .app_state
            .secret_encryption()
            .reset_decrypt_call_count();
        let response = wrong_profile
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({"model": wrong_profile.requested_model(), "input": "hello"}),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            wrong_profile
                .app_state
                .secret_encryption()
                .decrypt_call_count(),
            0
        );

        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn models_routes_apply_static_kind_and_source_operation_filters_without_exposing_kind() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("models-kind-filter", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        cyder_database::model::ModelRepository::create(
            &router.app_state.database(),
            router.provider_id,
            "embedding-model",
            None,
            ModelKind::Embedding,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("embedding model should create");
        cyder_database::model::ModelRepository::create(
            &router.app_state.database(),
            router.provider_id,
            "rerank-model",
            None,
            ModelKind::Rerank,
            cyder_domain::enums::BillingMode::Metered,
            true,
        )
        .await
        .expect("rerank model should create");
        router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                router.source_id,
                RequestPatchVariantInput {
                    source_id: router.source_id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(0.2))),
                        description: Some("models kind filter".to_string()),
                    }],
                },
            )
            .await
            .expect("chat suffix should create");
        for (path, auth, allowed_embedding) in [
            ("/openai/v1/models", DownstreamAuth::Bearer, true),
            ("/responses/models", DownstreamAuth::Bearer, false),
            ("/responses/v1/models", DownstreamAuth::Bearer, false),
            ("/anthropic/v1/models", DownstreamAuth::XApiKey, false),
            ("/gemini/v1/models", DownstreamAuth::GeminiQuery, false),
        ] {
            let response = router.send_models(path, auth).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("models response should read");
            let body: Value = serde_json::from_slice(&bytes).expect("models response should parse");
            let serialized = serde_json::to_string(&body).unwrap();
            assert!(serialized.contains(&router.model_name), "{path}");
            assert!(
                serialized.contains(&format!("{}-fast", router.model_name)),
                "{path}"
            );
            assert!(!serialized.contains("kind-guard"));
            assert_eq!(
                serialized.contains("embedding-model"),
                allowed_embedding,
                "{path}"
            );
            assert!(!serialized.contains("rerank-model"), "{path}");
            assert!(!serialized.contains("embedding-model-fast"), "{path}");
            assert!(!serialized.contains("model_kind"), "{path}");
        }

        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}
