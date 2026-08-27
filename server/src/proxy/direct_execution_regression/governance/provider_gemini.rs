use super::*;

#[test]
fn r3_19_gemini_invalid_model_fails_before_credentials_and_network() {
    const SENTINEL: &str = "gemini-invalid-model-private-marker";
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .expect("Gemini fixture");
    for profile_type in [UpstreamProfileType::Gemini, UpstreamProfileType::Vertex] {
        let fixture = fixture.clone();
        let case_name = format!("r3-19-gemini-invalid-model-{profile_type:?}");
        run_case(&case_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if profile_type == UpstreamProfileType::Vertex {
                router
                    .replace_default_gemini_profile_in_place(&upstream.base_url, profile_type)
                    .await;
            }
            crate::database::model::ModelRepository::update(
                &router.app_state.database(),
                router.model_id,
                &UpdateModelData {
                    model_name: None,
                    real_model_name: Some(Some(format!("models/{SENTINEL}"))),
                    billing_mode: None,
                    is_enabled: None,
                },
            )
            .await
            .expect("invalid legacy model state should seed");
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

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid model response");
            wait_for_artifact_success(&router.app_state, 2).await;
            assert_eq!(
                router
                    .app_state
                    .artifact_writer()
                    .runtime_snapshot()
                    .success_total,
                2,
                "pre-upstream failure must capture its request and formed error response"
            );
            assert!(!String::from_utf8_lossy(&body).contains(SENTINEL));
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "credential decryption precedes Vertex OAuth, so zero decrypt also proves zero OAuth"
            );
            assert!(upstream.requests().await.is_empty());
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("provider_configuration_error")
            );
            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &log.request_id,
            )
            .await
            .expect("pre-materialization failure Artifact metadata should query");
            assert_eq!(artifacts.len(), 2);
            assert_eq!(
                artifacts[0].initial_manifest.artifact_kind(),
                crate::domain::request_evidence::ArtifactKindV4::DownstreamRequest
            );
            assert_eq!(
                artifacts[1].initial_manifest.artifact_kind(),
                crate::domain::request_evidence::ArtifactKindV4::DownstreamResponse
            );
            assert_eq!(log.actual_response_mode, ActualResponseMode::NonStreaming);
            assert_eq!(log.downstream_http_status, Some(500));
            assert!(!log.error_summary.unwrap_or_default().contains(SENTINEL));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_gemini_post_patch_target_validation_precedes_credentials_and_network() {
    const SENTINEL: &str = "gemini-invalid-body-private-marker";
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .expect("Gemini fixture");
    for profile_type in [UpstreamProfileType::Gemini, UpstreamProfileType::Vertex] {
        let fixture = fixture.clone();
        let case_name = format!("r3-19-gemini-post-patch-final-validation-{profile_type:?}");
        run_case(&case_name.clone(), move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if profile_type == UpstreamProfileType::Vertex {
                router
                    .replace_default_gemini_profile_in_place(&upstream.base_url, profile_type)
                    .await;
            }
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
                            target: "/contents/0/parts".to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!(SENTINEL))),
                            description: Some("R3.19 post-Patch body validation".to_string()),
                        }],
                    },
                )
                .await
                .expect("ordinary body Patch should save");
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

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("invalid target response body");
            assert!(!String::from_utf8_lossy(&body).contains(SENTINEL));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty());
            assert!(
                profile_type != UpstreamProfileType::Vertex
                    || !vertex_token_is_cached_for_test(router.provider_key_id),
                "{case_name}: Vertex OAuth must not begin"
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("provider_configuration_error")
            );
            assert!(!log.error_summary.unwrap_or_default().contains(SENTINEL));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn r3_19_unrepresentable_gemini_request_controls_are_precredential_zero_call() {
    let (_, fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Openai)
        .expect("OpenAI to Gemini target fixture");
    for (case_name, field) in [
        ("multiple-candidates", json!({"n":2})),
        ("logprobs", json!({"logprobs":true})),
        ("logit-bias", json!({"logit_bias":{"1":1}})),
        (
            "prediction",
            json!({"prediction":{"type":"content","content":"private-marker"}}),
        ),
        ("output-audio", json!({"modalities":["text","audio"]})),
        ("web-search", json!({"web_search_options":{}})),
        ("seed-overflow", json!({"seed":2147483648_i64})),
    ] {
        let fixture = fixture.clone();
        let runtime_name = format!("r3-19-gemini-zero-call-{case_name}");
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
            let mut request = json!({
                "model":"$REQUESTED_MODEL",
                "messages":[{"role":"user","content":"hello"}]
            });
            request
                .as_object_mut()
                .expect("request object")
                .extend(field.as_object().expect("field object").clone());

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case_name}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("rejection response should read");
            assert!(!String::from_utf8_lossy(&body).contains("private-marker"));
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
fn r3_19_gemini_and_vertex_unsafe_collection_query_is_precredential_zero_call() {
    const SENTINEL: &str = "profile-query-private-marker";
    let (_, native_fixture) = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .expect("native Gemini unsafe-profile fixture");

    for profile_type in [UpstreamProfileType::Gemini, UpstreamProfileType::Vertex] {
        let mut fixture = native_fixture.clone();
        fixture.profile_type = profile_type.clone();
        let case_name = format!("r3-19-unsafe-profile-query-{profile_type:?}");
        let runtime_name = case_name.clone();
        run_case(&runtime_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            if profile_type == UpstreamProfileType::Vertex {
                router
                    .replace_default_gemini_profile_in_place(
                        &upstream.base_url,
                        UpstreamProfileType::Vertex,
                    )
                    .await;
            }
            let unsafe_base = match profile_type {
                UpstreamProfileType::Gemini => {
                    format!("{}/v1beta/models?key={SENTINEL}", upstream.base_url)
                }
                UpstreamProfileType::Vertex => format!(
                    "{}/v1/projects/project-fixture/locations/us-central1/publishers/google/models?trace={SENTINEL}",
                    upstream.base_url
                ),
                _ => unreachable!(),
            };
            crate::database::provider::UpstreamSourceRepository::update(
                &router.app_state.database(),
                router.source_id,
                router.provider_id,
                &UpdateUpstreamSourceData {
                    base_url: Some(unsafe_base),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("unsafe legacy collection URL should seed");
            router
                .app_state
                .catalog()
                .invalidate_provider(router.provider_id, Some(&router.provider_key))
                .await
                .expect("unsafe Source cache should invalidate");
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send(&fixture, false, &fixture.request.downstream)
                .await;

            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("unsafe profile rejection should read");
            assert!(!String::from_utf8_lossy(&body).contains(SENTINEL));
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            assert!(upstream.requests().await.is_empty(), "{case_name}");
            assert!(
                profile_type != UpstreamProfileType::Vertex
                    || !vertex_token_is_cached_for_test(router.provider_key_id),
                "{case_name}: zero Vertex OAuth"
            );
            let log = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(
                log.error_code.as_deref(),
                Some("provider_configuration_error"),
                "{case_name}"
            );
            assert!(
                !log.error_summary
                    .as_deref()
                    .unwrap_or_default()
                    .contains(SENTINEL),
                "{case_name}"
            );
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn gemini_openai_profile_rejects_unknown_and_conflicting_chat_fields_before_credentials() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    for (case, extension) in [
        (
            "unknown",
            json!({"payload-secret-marker": {"enabled": true}}),
        ),
        (
            "reasoning-conflict",
            json!({
                "reasoning_effort": "low",
                "extra_body": {
                    "google": {"thinking_config": {"thinking_level": "low"}}
                }
            }),
        ),
    ] {
        let fixture = fixture.clone();
        run_case(case, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let source_id = router
                .replace_default_openai_profile_in_place(
                    &upstream.base_url,
                    UpstreamProfileType::GeminiOpenai,
                )
                .await;
            let mut request = fixture.request.downstream.clone();
            request
                .as_object_mut()
                .expect("request must be an object")
                .extend(
                    extension
                        .as_object()
                        .expect("extension fixture must be an object")
                        .clone(),
                );
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router.send(&fixture, false, &request).await;

            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case}");
            let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("strict Profile rejection response should read");
            assert!(
                !String::from_utf8_lossy(&response_body).contains("payload-secret-marker"),
                "{case}: rejected request data must not leak"
            );
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{case}: strict validation must precede credential decryption"
            );
            assert!(upstream.requests().await.is_empty(), "{case}");
            router
                .wait_for_record_for_source(source_id, RequestRecordStatus::Error)
                .await;
            upstream.shutdown().await;
        });
    }
}

#[test]
fn gemini_openai_profile_revalidates_patch_output_before_credentials() {
    let (_, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case("gemini-openai-patch", move |context| async move {
        let upstream = TestUpstream::spawn(ScriptedReply::Json {
            status: StatusCode::OK,
            body: fixture.non_stream.upstream_response.clone(),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let source_id = router
            .replace_default_openai_profile_in_place(
                &upstream.base_url,
                UpstreamProfileType::GeminiOpenai,
            )
            .await;
        router
            .app_state
            .admin()
            .request_patch
            .create_source_variant(
                source_id,
                RequestPatchVariantInput {
                    source_id,
                    model_id: None,
                    suffix: None,
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/payload-secret-marker".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!({"enabled": true}))),
                        description: Some("strict post-Patch validation".to_string()),
                    }],
                },
            )
            .await
            .expect("unknown extension Patch should save before Profile validation");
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

        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("strict post-Patch rejection response should read");
        assert!(!String::from_utf8_lossy(&response_body).contains("payload-secret-marker"));
        assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}
