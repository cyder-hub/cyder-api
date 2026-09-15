use super::*;

#[test]
fn r99_gateway_closure_inflight_request_keeps_frozen_credentials_after_both_rotations() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let (upstream, reply_gate) = TestUpstream::spawn_gated_json(
            StatusCode::OK,
            fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let old_api_key_credential_id = cyder_database::api_key::ApiKeyRepository::get_by_id(
            &router.app_state.database(),
            router.downstream_api_key_id,
        )
        .await
        .expect("initial downstream API key should load")
        .credential_id;
        let old_provider_credential_id = router.provider_key_id;

        let in_flight_router = Arc::clone(&router);
        let in_flight_fixture = fixture.clone();
        let in_flight = tokio::spawn(async move {
            let response = in_flight_router
                .send(
                    &in_flight_fixture,
                    false,
                    &in_flight_fixture.request.downstream,
                )
                .await;
            let request_id = canonical_request_id(&response);
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("in-flight response should remain readable after credential rotation");
            (status, request_id, body)
        });
        reply_gate.wait_arrived().await;
        let captured_before_rotation = upstream.requests().await;
        assert_eq!(captured_before_rotation.len(), 1);
        assert_eq!(
            captured_before_rotation[0]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer provider-baseline-secret")
        );

        let rotated_api_key = router
            .app_state
            .admin()
            .api_key
            .rotate_api_key(router.downstream_api_key_id)
            .await
            .expect("downstream API key should rotate while the request is in flight");
        let new_provider_credential_id = router
            .replace_provider_secret("provider-rotated-secret")
            .await;
        assert_ne!(rotated_api_key.credential_id, old_api_key_credential_id);
        assert_ne!(new_provider_credential_id, old_provider_credential_id);

        reply_gate.release();
        let (in_flight_status, in_flight_request_id, in_flight_body) = in_flight.await.unwrap();
        assert_eq!(in_flight_status, StatusCode::OK);
        assert!(!in_flight_body.is_empty());
        router.app_state.flush_request_records().await;
        let in_flight_record = RequestRecordRepository::get_by_request_id(
            &router.app_state.database(),
            &in_flight_request_id,
        )
        .await
        .expect("in-flight request should persist its frozen evidence identity");
        assert_eq!(in_flight_record.status, RequestRecordStatus::Success);
        assert_eq!(
            in_flight_record.api_key.credential_id,
            old_api_key_credential_id
        );
        assert_eq!(
            in_flight_record.provider_key_id,
            Some(old_provider_credential_id)
        );

        let rejected = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
        axum::body::to_bytes(rejected.into_body(), usize::MAX)
            .await
            .expect("old downstream key rejection should be readable");
        assert_eq!(upstream.requests().await.len(), 1);

        let accepted = router
            .send_with_downstream_key(
                &fixture,
                false,
                &fixture.request.downstream,
                &rotated_api_key.api_key,
            )
            .await;
        assert_eq!(accepted.status(), StatusCode::OK);
        let accepted_request_id = canonical_request_id(&accepted);
        axum::body::to_bytes(accepted.into_body(), usize::MAX)
            .await
            .expect("new downstream key response should be readable");
        router.app_state.flush_request_records().await;
        let accepted_record = RequestRecordRepository::get_by_request_id(
            &router.app_state.database(),
            &accepted_request_id,
        )
        .await
        .expect("new credential request should persist evidence");
        assert_eq!(accepted_record.status, RequestRecordStatus::Success);
        assert_eq!(
            accepted_record.api_key.credential_id,
            rotated_api_key.credential_id
        );
        assert_eq!(
            accepted_record.provider_key_id,
            Some(new_provider_credential_id)
        );
        let captured_after_rotation = upstream.requests().await;
        assert_eq!(captured_after_rotation.len(), 2);
        assert_eq!(
            captured_after_rotation[1]
                .headers
                .get("authorization")
                .and_then(|value| value.to_str().ok()),
            Some("Bearer provider-rotated-secret")
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_freezes_provider_key_identity_before_auth_header_materialization_failure() {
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
        let runtime_provider_key_id = router.replace_provider_secret("valid\ninvalid").await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("provider auth materialization failure should be readable");
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("provider auth materialization failure should persist one RequestRecord");

        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::Materialize);
        assert_eq!(
            record.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.source_id, Some(router.source_id));
        assert_eq!(record.provider_key_id, Some(runtime_provider_key_id));
        assert_eq!(record.provider_key_prefix.as_deref(), Some("vali"));
        assert_eq!(record.provider_key_last4.as_deref(), Some("alid"));
        assert!(record.upstream_request_target.is_some());
        assert!(record.upstream_http_status.is_none());
        assert!(record.upstream_request_sent_after_ms.is_none());
        assert!(upstream.requests().await.is_empty());
        let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("provider auth materialization failure diagnostics should persist");
        assert_eq!(
            diagnostics
                .events
                .iter()
                .filter(|event| event.kind.starts_with("PROVIDER_KEY_"))
                .map(|event| event.kind.as_str())
                .collect::<Vec<_>>(),
            vec!["PROVIDER_KEY_SELECTED"]
        );
        assert_eq!(diagnostics.provider_keys.len(), 1);
        assert!(diagnostics.provider_keys[0].selected);
        assert_eq!(diagnostics.provider_keys[0].strategy, "QUEUE");
        assert_eq!(diagnostics.provider_keys[0].eligible_count, 1);
        assert_eq!(
            diagnostics.provider_keys[0].provider_key_id,
            record.provider_key_id
        );
        assert!(diagnostics.provider_keys[0].failure_kind.is_none());
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_freezes_provider_key_identity_before_secret_decryption_failure() {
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
        router.corrupt_provider_secret_ciphertext().await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("provider decryption failure should be readable");
        wait_for_artifact_success(&router.app_state, 3).await;
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("provider decryption failure should persist one RequestRecord");

        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.downstream_http_status, Some(500));
        assert_eq!(record.terminal_stage, ExecutionStage::Governance);
        assert_eq!(
            record.error_code.as_deref(),
            Some("provider_configuration_error")
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.source_id, Some(router.source_id));
        assert_eq!(record.provider_key_id, Some(router.provider_key_id));
        assert_eq!(record.provider_key_prefix.as_deref(), Some("prov"));
        assert_eq!(record.provider_key_last4.as_deref(), Some("cret"));
        assert!(record.upstream_request_target.is_some());
        assert!(record.upstream_http_status.is_none());
        assert!(record.upstream_request_sent_after_ms.is_none());
        assert!(upstream.requests().await.is_empty());
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            &router.app_state.database(),
            &request_id,
        )
        .await
        .expect("post-materialization credential failure Artifact metadata should query");
        assert_eq!(artifacts.len(), 3);
        assert_eq!(
            artifacts[2].initial_manifest.artifact_kind(),
            cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
        );
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_connect_failure_keeps_preformed_facts_and_nulls_later_facts() {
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
        let base_url = upstream.base_url.clone();
        let router = RouterFixture::new(context, &fixture, &base_url).await;
        upstream.shutdown().await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("connect failure response should be readable");
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("connect failure should persist one RequestRecord");

        assert_eq!(record.status, RequestRecordStatus::Error);
        assert_eq!(record.terminal_stage, ExecutionStage::Connect);
        assert_eq!(record.visibility, ResponseVisibility::NotVisible);
        assert!(record.provider_id.is_some());
        assert!(record.model_id.is_some());
        assert!(record.source_id.is_some());
        assert_eq!(record.provider_key_id, Some(router.provider_key_id));
        assert!(record.upstream_request_target.is_some());
        assert!(record.upstream_request_sent_after_ms.is_some());
        assert!(record.upstream_response_headers_after_ms.is_none());
        assert!(record.upstream_first_body_chunk_after_ms.is_none());
        assert!(record.first_response_body_after_ms.is_none());
        assert!(record.first_token_after_ms.is_none());
        assert!(record.upstream_http_status.is_none());
    });
}

#[test]
fn request_record_generation_protocol_matrix_persists_one_typed_target_per_cell() {
    let target_fixtures = [
        ("openai", openai_target_fixtures()),
        ("responses", responses_target_fixtures()),
        ("anthropic", anthropic_target_fixtures()),
        ("gemini", gemini_target_fixtures()),
    ];

    for (upstream_name, fixtures) in target_fixtures {
        for (downstream_name, fixture) in fixtures {
            let cell_name = format!("{downstream_name}-to-{upstream_name}-request-record");
            let assertion_name = cell_name.clone();
            run_case(&cell_name, move |context| async move {
                let cell_name = assertion_name;
                let upstream = TestUpstream::spawn(ScriptedReply::Json {
                    status: StatusCode::OK,
                    body: fixture.non_stream.upstream_response.clone(),
                })
                .await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                let sink = router.install_recording_persisted_sink();
                let downstream_bytes = serde_json::to_vec(&render_value(
                    &fixture.request.downstream,
                    &router.requested_model(),
                ))
                .expect("matrix downstream request should serialize");
                let upstream_response_bytes =
                    serde_json::to_vec(&fixture.non_stream.upstream_response)
                        .expect("matrix upstream response should serialize");

                let response = router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{cell_name}");
                let request_id = assert_downstream_request_identity(&response);
                let downstream_response_bytes =
                    axum::body::to_bytes(response.into_body(), usize::MAX)
                        .await
                        .expect("matrix response should be readable");
                wait_for_artifact_success(&router.app_state, 4).await;
                sink.wait_for_count(1).await;
                router.app_state.flush_request_records().await;
                let record = RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("matrix cell should persist one RequestRecord");
                let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("matrix cell should persist four Artifact manifests");
                let captured_requests = upstream.requests().await;
                assert_eq!(artifacts.len(), 4, "{cell_name}");
                assert_eq!(captured_requests.len(), 1, "{cell_name}");
                for (artifact, kind, expected_body) in [
                    (
                        &artifacts[0],
                        cyder_domain::request_evidence::ArtifactKindV4::DownstreamRequest,
                        downstream_bytes.as_slice(),
                    ),
                    (
                        &artifacts[1],
                        cyder_domain::request_evidence::ArtifactKindV4::UpstreamRequest,
                        captured_requests[0].body.as_ref(),
                    ),
                    (
                        &artifacts[2],
                        cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
                        upstream_response_bytes.as_slice(),
                    ),
                    (
                        &artifacts[3],
                        cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse,
                        downstream_response_bytes.as_ref(),
                    ),
                ] {
                    assert_eq!(
                        artifact.initial_manifest.artifact_kind(),
                        kind,
                        "{cell_name}"
                    );
                    assert_eq!(
                        artifact.initial_manifest.capture_outcome(),
                        cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Complete,
                        "{cell_name}"
                    );
                    assert_eq!(
                        artifact.initial_manifest.original_size_bytes(),
                        i64::try_from(expected_body.len()).ok(),
                        "{cell_name}"
                    );
                    let expected_sha256 = format!("{:x}", Sha256::digest(expected_body));
                    assert_eq!(
                        artifact.initial_manifest.content_sha256(),
                        Some(expected_sha256.as_str()),
                        "{cell_name}"
                    );
                    assert_s3_manifest_projection_equivalent(
                        &artifact.initial_manifest,
                        &cell_name,
                    );
                }

                let upstream_protocol =
                    upstream_runtime_profile(&fixture.profile_type).upstream_protocol;
                let same_wire = matches!(
                    (fixture.protocol, upstream_protocol),
                    (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
                        | (DownstreamProtocol::Responses, UpstreamProtocol::Responses)
                        | (DownstreamProtocol::Anthropic, UpstreamProtocol::Anthropic)
                        | (DownstreamProtocol::Gemini, UpstreamProtocol::Gemini)
                );
                assert_eq!(
                    artifacts[2].initial_manifest.content_sha256()
                        == artifacts[3].initial_manifest.content_sha256(),
                    same_wire,
                    "{cell_name}: response hash relation must reflect actual same/cross-wire bytes"
                );
                let expected_selection_reason = match (fixture.protocol, upstream_protocol) {
                    (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
                    | (DownstreamProtocol::Responses, UpstreamProtocol::Responses)
                    | (DownstreamProtocol::Anthropic, UpstreamProtocol::Anthropic)
                    | (DownstreamProtocol::Gemini, UpstreamProtocol::Gemini) => "protocol_match",
                    _ => "provider_default_transform",
                };

                assert_eq!(
                    record.operation,
                    RequestOperation::Generation,
                    "{cell_name}"
                );
                assert_eq!(record.downstream_protocol, fixture.protocol, "{cell_name}");
                assert_eq!(
                    record.stream_mode,
                    RequestStreamMode::NonStreaming,
                    "{cell_name}"
                );
                assert_eq!(record.status, RequestRecordStatus::Success, "{cell_name}");
                assert_eq!(
                    record.actual_response_mode,
                    ActualResponseMode::NonStreaming,
                    "{cell_name}"
                );
                assert_generation_usage_fact(
                    &router,
                    &record,
                    upstream_protocol,
                    false,
                    &cell_name,
                )
                .await;
                assert_eq!(record.downstream_http_status, Some(200), "{cell_name}");
                assert_eq!(
                    record.terminal_stage,
                    ExecutionStage::DownstreamSend,
                    "{cell_name}"
                );
                assert_eq!(
                    record.visibility,
                    ResponseVisibility::HeadersCommitted,
                    "{cell_name}"
                );
                assert_eq!(
                    record.requested_model_name.as_deref(),
                    Some(router.requested_model().as_str()),
                    "{cell_name}"
                );
                assert_eq!(record.provider_id, Some(router.provider_id), "{cell_name}");
                assert_eq!(record.model_id, Some(router.model_id), "{cell_name}");
                assert_eq!(record.source_id, Some(router.source_id), "{cell_name}");
                assert_eq!(
                    record.source_profile_type.as_ref(),
                    Some(&fixture.profile_type),
                    "{cell_name}"
                );
                assert_eq!(
                    record.upstream_protocol,
                    Some(upstream_protocol),
                    "{cell_name}"
                );
                assert_eq!(
                    record.source_selection_reason.as_deref(),
                    Some(expected_selection_reason),
                    "{cell_name}"
                );
                assert_eq!(
                    record.provider_key_id,
                    Some(router.provider_key_id),
                    "{cell_name}"
                );
                assert_eq!(record.provider_key_prefix.as_deref(), Some("prov"));
                assert_eq!(record.provider_key_last4.as_deref(), Some("cret"));
                assert!(record.upstream_request_target.is_some(), "{cell_name}");
                assert_eq!(record.upstream_http_status, Some(200), "{cell_name}");
                assert_eq!(captured_requests.len(), 1, "{cell_name}");
                assert_eq!(sink.contexts.lock().await.len(), 1, "{cell_name}");
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn request_record_keeps_usd_initial_capture_when_best_effort_usd_fx_is_missing() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let credit_before =
            configure_metered_ready_router_with_fixtures(&router, "CNY", "JPY", "CNY").await;

        let response = router
            .send(&fixture, false, &fixture.request.downstream)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("best-effort USD request response should be readable");
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("best-effort USD request should persist one RequestRecord");
        assert_eq!(record.status, RequestRecordStatus::Success);
        let evidence = assert_usd_evidence_for_terminal(&router, &record).await;
        let initial = evidence.initial_payload.unwrap();
        assert_eq!(
            initial.payload.valuation().unavailable().unwrap().reason(),
            cyder_domain::cost::UsdUnavailableReason::FxLookupFailed
        );
        assert!(evidence.fact.is_none());
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_keeps_dispatch_billing_and_usd_snapshots_during_upstream_delay() {
    let (name, fixture) = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .expect("openai fixture");
    run_case(name, move |context| async move {
        let (upstream, reply_gate) = TestUpstream::spawn_gated_json(
            StatusCode::OK,
            fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let credit_before = configure_metered_ready_router(&router).await;
        let in_flight_router = Arc::clone(&router);
        let in_flight_fixture = fixture.clone();
        let in_flight = tokio::spawn(async move {
            let response = in_flight_router
                .send(
                    &in_flight_fixture,
                    false,
                    &in_flight_fixture.request.downstream,
                )
                .await;
            let request_id = canonical_request_id(&response);
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("delayed metered response should be readable");
            (status, request_id, body)
        });
        reply_gate.wait_arrived().await;

        router
            .app_state
            .admin()
            .fx_rate
            .record_manual(RecordManualFxRateCommand {
                operation_id: uuid::Uuid::new_v4(),
                base_currency: CurrencyCode::parse("USD").unwrap(),
                quote_currency: CurrencyCode::parse("CNY").unwrap(),
                rate_picos: 8_000_000_000_000,
                reason: "post-dispatch rotation must not rewrite frozen billing".to_string(),
            })
            .await
            .expect("post-dispatch FX rotation should succeed");
        reply_gate.release();

        let (status, request_id, body) = in_flight.await.unwrap();
        assert_eq!(status, StatusCode::OK);
        assert!(!body.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .expect("delayed metered request should persist one RequestRecord");
        let cost =
            CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
                .await
                .unwrap()
                .expect("delayed metered request should persist CostFact");
        let source_amount = cost
            .fact
            .calculated()
            .or_else(|| cost.fact.known_subtotal())
            .expect("delayed metered request should have a source amount");
        let settlement = CreditAccountRepository::load_settlement_by_request(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .unwrap()
        .expect("delayed metered request should persist CreditSettlement");
        assert_eq!(
            settlement.converted_amount_picos,
            Some(
                cyder_domain::fx::FxRatio::try_new(7, 1)
                    .unwrap()
                    .convert_picos(source_amount.amount_picos)
                    .unwrap(),
            )
        );
        let evidence = assert_usd_evidence_for_terminal(&router, &record).await;
        let usd_fact = evidence.fact.expect("USD source is available immediately");
        assert_eq!(usd_fact.fact.usd_amount_picos(), source_amount.amount_picos);
        assert_eq!(
            usd_fact.fact.fx().ratio(),
            cyder_domain::fx::FxRatio::same_currency()
        );
        assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
        assert_eq!(upstream.requests().await.len(), 1);
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_generation_routes_persist_typed_metadata_for_every_protocol_and_alias() {
    for (name, fixture) in fixtures() {
        run_case(name, move |context| async move {
            let upstream = TestUpstream::spawn(ScriptedReply::Json {
                status: StatusCode::OK,
                body: fixture.non_stream.upstream_response.clone(),
            })
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let sink = router.install_recording_persisted_sink();
            let paths = match fixture.protocol {
                DownstreamProtocol::Openai => vec![
                    "/openai/chat/completions".to_string(),
                    "/openai/v1/chat/completions".to_string(),
                ],
                DownstreamProtocol::Responses => vec![
                    "/responses/responses".to_string(),
                    "/responses/v1/responses".to_string(),
                ],
                DownstreamProtocol::Anthropic => vec![
                    "/anthropic/messages".to_string(),
                    "/anthropic/v1/messages".to_string(),
                ],
                DownstreamProtocol::Gemini => vec![
                    "/gemini/models/$REQUESTED_MODEL:generateContent".to_string(),
                    "/gemini/v1/models/$REQUESTED_MODEL:generateContent".to_string(),
                    "/gemini/v1beta/models/$REQUESTED_MODEL:generateContent".to_string(),
                ],
            };

            for path in &paths {
                let mut route_fixture = fixture.clone();
                route_fixture.downstream_path = path.clone();
                let response = router
                    .send(&route_fixture, false, &route_fixture.request.downstream)
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{name}: {path}");
                let request_id = assert_downstream_request_identity(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("generation alias response should be readable");
                router.app_state.flush_request_records().await;
                let record = RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("generation alias should persist one RequestRecord");
                assert_eq!(record.operation, RequestOperation::Generation, "{path}");
                assert_eq!(record.downstream_protocol, fixture.protocol, "{path}");
                assert_eq!(
                    record.stream_mode,
                    RequestStreamMode::NonStreaming,
                    "{path}"
                );
                assert_eq!(record.status, RequestRecordStatus::Success, "{path}");
            }

            sink.wait_for_count(paths.len()).await;
            assert_eq!(sink.contexts.lock().await.len(), paths.len());
            assert_eq!(upstream.requests().await.len(), paths.len());
            upstream.shutdown().await;
        });
    }
}

#[test]
fn request_record_utility_routes_persist_explicit_operation_metadata_for_every_alias() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("task-5-embedding-aliases", {
        let fixture = fixture.clone();
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({
                    "object": "list",
                    "data": [],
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
                .update_source_operation(UpdateUpstreamSourceData {
                    embeddings_enabled: Some(true),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                })
                .await;
            for path in ["/openai/embeddings", "/openai/v1/embeddings"] {
                let response = router
                    .send_raw_post(
                        path.to_string(),
                        json!({"model": router.requested_model(), "input": "hello"}),
                        DownstreamAuth::Bearer,
                    )
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                let request_id = canonical_request_id(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("embedding alias response should be readable");
                router.app_state.flush_request_records().await;
                let record = RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("embedding alias should persist one RequestRecord");
                assert_eq!(record.operation, RequestOperation::Embedding, "{path}");
                assert_eq!(record.downstream_protocol, DownstreamProtocol::Openai);
                assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
                assert_eq!(record.status, RequestRecordStatus::Success);
                assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
                assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
                assert_eq!(record.provider_id, Some(router.provider_id));
                assert_eq!(record.model_id, Some(router.model_id));
                assert_eq!(record.source_id, Some(router.source_id));
                assert_eq!(record.provider_key_id, Some(router.provider_key_id));
                assert_eq!(record.upstream_protocol, Some(UpstreamProtocol::Openai));
                assert_eq!(record.upstream_http_status, Some(200));
                assert_eq!(
                    record.actual_response_mode,
                    ActualResponseMode::NonStreaming
                );
                assert_eq!(record.downstream_http_status, Some(200));
                let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("Embedding response Artifact metadata should query");
                assert_eq!(artifacts.len(), 4);
                assert_eq!(
                    artifacts[2].initial_manifest.artifact_kind(),
                    cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
                );
                assert_eq!(
                    artifacts[3].initial_manifest.artifact_kind(),
                    cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
                );
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
            }
            assert_eq!(upstream.requests().await.len(), 2);
            upstream.shutdown().await;
        }
    });

    run_case("task-5-rerank-aliases", {
        let fixture = fixture.clone();
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                json!({"results": [{"index": 0, "score": 0.9}]}),
            )
            .await;
            let router = RouterFixture::new_with_model_kind(
                context,
                &fixture,
                &upstream.base_url,
                ModelKind::Rerank,
            )
            .await;
            let runtime_source_id = router
                .replace_default_openai_profile_in_place(
                    &upstream.base_url,
                    UpstreamProfileType::OpenaiCompatible,
                )
                .await;
            router
                .update_source_operation(UpdateUpstreamSourceData {
                    rerank_enabled: Some(true),
                    updated_at: chrono::Utc::now().timestamp_millis(),
                    ..UpdateUpstreamSourceData::test_defaults()
                })
                .await;
            for path in ["/openai/rerank", "/openai/v1/rerank"] {
                let response = router
                    .send_raw_post(
                        path.to_string(),
                        json!({
                            "model": router.requested_model(),
                            "query": "hello",
                            "documents": ["world"]
                        }),
                        DownstreamAuth::Bearer,
                    )
                    .await;
                assert_eq!(response.status(), StatusCode::OK, "{path}");
                let request_id = canonical_request_id(&response);
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("rerank alias response should be readable");
                router.app_state.flush_request_records().await;
                let record = RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("rerank alias should persist one RequestRecord");
                assert_eq!(record.operation, RequestOperation::Rerank, "{path}");
                assert_eq!(record.downstream_protocol, DownstreamProtocol::Openai);
                assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
                assert_eq!(record.status, RequestRecordStatus::Success);
                assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
                assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
                assert_eq!(record.provider_id, Some(router.provider_id));
                assert_eq!(record.model_id, Some(router.model_id));
                assert_eq!(record.source_id, Some(runtime_source_id));
                assert_eq!(record.provider_key_id, Some(router.provider_key_id));
                assert_eq!(record.upstream_protocol, Some(UpstreamProtocol::Openai));
                assert_eq!(record.upstream_http_status, Some(200));
                assert_eq!(
                    record.actual_response_mode,
                    ActualResponseMode::NonStreaming
                );
                assert_eq!(record.downstream_http_status, Some(200));
                let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .expect("Rerank response Artifact metadata should query");
                assert_eq!(artifacts.len(), 4);
                assert_eq!(
                    artifacts[2].initial_manifest.artifact_kind(),
                    cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
                );
                assert_eq!(
                    artifacts[3].initial_manifest.artifact_kind(),
                    cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
                );
                assert_artifact_runtime_released(&router.app_state, &request_id).await;
            }
            assert_eq!(upstream.requests().await.len(), 2);
            upstream.shutdown().await;
        }
    });

    let gemini_fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "gemini")
        .map(|(_, fixture)| fixture)
        .expect("gemini fixture");
    run_case("task-5-count-tokens-aliases", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"totalTokens": 1})).await;
        let router = RouterFixture::new(context, &gemini_fixture, &upstream.base_url).await;
        for version in [None, Some("v1"), Some("v1beta")] {
            let prefix = version.map_or_else(|| "/gemini".to_string(), |v| format!("/gemini/{v}"));
            let path = format!(
                "{prefix}/models/{}:countTokens?key={}",
                router.requested_model(),
                router.downstream_key
            );
            let response = router
                .send_raw_post(
                    path.clone(),
                    json!({"contents": [{"parts": [{"text": "hello"}]}]}),
                    DownstreamAuth::Bearer,
                )
                .await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let request_id = canonical_request_id(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("CountTokens alias response should be readable");
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("CountTokens alias should persist one RequestRecord");
            assert_eq!(record.operation, RequestOperation::CountTokens, "{path}");
            assert_eq!(record.downstream_protocol, DownstreamProtocol::Gemini);
            assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
            assert_eq!(record.status, RequestRecordStatus::Success);
            assert_eq!(record.terminal_stage, ExecutionStage::DownstreamSend);
            assert_eq!(record.visibility, ResponseVisibility::HeadersCommitted);
            assert_eq!(record.provider_id, Some(router.provider_id));
            assert_eq!(record.model_id, Some(router.model_id));
            assert_eq!(record.source_id, Some(router.source_id));
            assert_eq!(record.provider_key_id, Some(router.provider_key_id));
            assert_eq!(record.upstream_protocol, Some(UpstreamProtocol::Gemini));
            assert_eq!(record.upstream_http_status, Some(200));
            assert_eq!(
                record.actual_response_mode,
                ActualResponseMode::NonStreaming
            );
            assert_eq!(record.downstream_http_status, Some(200));
            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("CountTokens response Artifact metadata should query");
            assert_eq!(artifacts.len(), 4);
            assert_eq!(
                artifacts[2].initial_manifest.artifact_kind(),
                cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse
            );
            assert_eq!(
                artifacts[3].initial_manifest.artifact_kind(),
                cyder_domain::request_evidence::ArtifactKindV4::DownstreamResponse
            );
            assert_artifact_runtime_released(&router.app_state, &request_id).await;
        }
        assert_eq!(upstream.requests().await.len(), 3);
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_models_list_routes_persist_one_targetless_success_for_every_alias() {
    let fixture = fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("openai fixture");
    run_case("task-5-models-list-aliases", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let sink = router.install_recording_persisted_sink();
        let routes = [
            (
                "/openai/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Openai,
            ),
            (
                "/openai/v1/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Openai,
            ),
            (
                "/responses/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Responses,
            ),
            (
                "/responses/v1/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Responses,
            ),
            (
                "/anthropic/models",
                DownstreamAuth::XApiKey,
                DownstreamProtocol::Anthropic,
            ),
            (
                "/anthropic/v1/models",
                DownstreamAuth::XApiKey,
                DownstreamProtocol::Anthropic,
            ),
            (
                "/gemini/models",
                DownstreamAuth::GeminiQuery,
                DownstreamProtocol::Gemini,
            ),
            (
                "/gemini/v1/models",
                DownstreamAuth::GeminiQuery,
                DownstreamProtocol::Gemini,
            ),
            (
                "/gemini/v1beta/models",
                DownstreamAuth::GeminiQuery,
                DownstreamProtocol::Gemini,
            ),
        ];

        for (path, auth, protocol) in routes {
            let response = router.send_models(path, auth).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let request_id = canonical_request_id(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Models List response should be readable");
            let record = router
                .wait_for_record_without_source(RequestRecordStatus::Success)
                .await;
            assert_eq!(record.request_id, request_id, "{path}");
            assert_eq!(record.operation, RequestOperation::ModelsList, "{path}");
            assert_eq!(record.downstream_protocol, protocol, "{path}");
            assert_eq!(
                record.stream_mode,
                RequestStreamMode::NonStreaming,
                "{path}"
            );
            assert_eq!(record.status, RequestRecordStatus::Success, "{path}");
            assert_eq!(
                record.actual_response_mode,
                ActualResponseMode::NonStreaming,
                "{path}"
            );
            assert_eq!(record.downstream_http_status, Some(200), "{path}");
            assert_eq!(
                record.terminal_stage,
                ExecutionStage::DownstreamSend,
                "{path}"
            );
            assert_eq!(
                record.visibility,
                ResponseVisibility::HeadersCommitted,
                "{path}"
            );
            assert!(record.requested_model_name.is_none(), "{path}");
            assert!(record.base_requested_model_name.is_none(), "{path}");
            assert!(record.resolved_patch_suffix.is_none(), "{path}");
            assert!(record.provider_id.is_none(), "{path}");
            assert!(record.provider_key.is_none(), "{path}");
            assert!(record.provider_name.is_none(), "{path}");
            assert!(record.model_id.is_none(), "{path}");
            assert!(record.model_name.is_none(), "{path}");
            assert!(record.real_model_name.is_none(), "{path}");
            assert!(record.model_kind.is_none(), "{path}");
            assert!(record.source_id.is_none(), "{path}");
            assert!(record.source_profile_type.is_none(), "{path}");
            assert!(record.upstream_protocol.is_none(), "{path}");
            assert!(record.source_selection_reason.is_none(), "{path}");
            assert!(record.provider_key_id.is_none(), "{path}");
            assert!(record.upstream_request_target.is_none(), "{path}");
            assert!(record.upstream_http_status.is_none(), "{path}");
            assert!(
                cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                    &router.app_state.database(),
                    record.internal_record_id(),
                )
                .await
                .expect("Models List UsageFact lookup should succeed")
                .is_none(),
                "{path}: Models List must not create a UsageFact"
            );
            let artifact = router.app_state.artifact_writer().runtime_snapshot();
            assert_eq!(artifact.success_total, 0, "{path}");
            assert_eq!(artifact.failure_total, 0, "{path}");
            assert_eq!(artifact.queue_depth, 0, "{path}");
            let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("Models List must have no Artifact metadata");
            assert!(artifacts.is_empty(), "{path}");
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .expect("Models List governance diagnostics should persist");
            assert_eq!(diagnostics.events.len(), 1, "{path}");
            assert_eq!(diagnostics.events[0].kind, "GOVERNANCE_ADMITTED", "{path}");
            assert_eq!(diagnostics.governance.len(), 1, "{path}");
            assert_eq!(diagnostics.governance[0].decision, "ADMITTED", "{path}");
        }

        sink.wait_for_count(routes.len()).await;
        assert_eq!(sink.contexts.lock().await.len(), routes.len());
        assert!(upstream.requests().await.is_empty());
        upstream.shutdown().await;
    });
}

#[test]
fn request_record_writer_rejection_does_not_change_sse_result() {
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
        router.app_state.evidence_writer().close_and_drain().await;

        let response = router
            .send(&fixture, true, &fixture.cancellation.downstream_request)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("writer rejection must not change the successful SSE body");
        assert_eq!(body, Bytes::from_static(b"data: [DONE]\n\n"));
        dropped.wait().await;
        router.app_state.flush_request_records().await;
        assert!(
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id,)
                .await
                .is_err()
        );
        let evidence = router.app_state.evidence_writer().snapshot();
        assert_eq!(evidence.gap_total, 1);
        assert_eq!(
            evidence.gaps_by_reason[&EvidenceGapReason::WriterNotAccepting],
            1
        );
        assert_eq!(upstream.requests().await.len(), 1);
        upstream.shutdown().await;
    });
}
