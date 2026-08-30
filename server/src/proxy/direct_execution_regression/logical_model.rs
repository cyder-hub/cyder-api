use super::*;

use cyder_database::api_key::UpdateApiKeyMetadataPayload;
use cyder_domain::{
    api_key::ApiKeyAclRuleInput, enums::RuleScope, logical_model::CreateLogicalModelInput,
};

const LOGICAL_ALIAS: &str = "public-chat";

fn openai_fixture() -> DirectExecutionFixture {
    fixtures()
        .into_iter()
        .find(|(name, _)| *name == "openai")
        .map(|(_, fixture)| fixture)
        .expect("OpenAI direct execution fixture")
}

async fn create_logical_model(
    router: &RouterFixture,
    name: &str,
    is_enabled: bool,
) -> cyder_database::logical_model::StoredLogicalModelDetail {
    router
        .app_state
        .admin()
        .logical_model
        .create(CreateLogicalModelInput {
            name: name.to_string(),
            description: Some("logical execution regression".to_string()),
            target_model_id: router.model_id,
            is_enabled,
        })
        .await
        .expect("Logical Model fixture should create")
}

fn acl_rule(
    effect: Action,
    scope: RuleScope,
    provider_id: Option<i64>,
    model_id: Option<i64>,
    logical_model_id: Option<i64>,
    priority: i32,
) -> ApiKeyAclRuleInput {
    ApiKeyAclRuleInput {
        id: None,
        effect,
        scope,
        provider_id,
        model_id,
        logical_model_id,
        priority,
        is_enabled: Some(true),
        description: None,
    }
}

async fn replace_acl(router: &RouterFixture, rules: Vec<ApiKeyAclRuleInput>) {
    router
        .app_state
        .admin()
        .api_key
        .update_api_key(
            router.downstream_api_key_id,
            UpdateApiKeyMetadataPayload {
                acl_rules: Some(rules),
                ..Default::default()
            },
        )
        .await
        .expect("API Key ACL fixture should update");
}

fn assert_logical_finite_public_identity(
    protocol: DownstreamProtocol,
    body: &Value,
    alias: &str,
    case_name: &str,
) {
    match protocol {
        DownstreamProtocol::Openai
        | DownstreamProtocol::Responses
        | DownstreamProtocol::Anthropic => {
            assert_eq!(
                body.get("model").and_then(Value::as_str),
                Some(alias),
                "{case_name}: finite public model identity"
            );
        }
        DownstreamProtocol::Gemini => {
            assert!(
                body.get("model").is_none(),
                "{case_name}: Gemini response must not invent a model field"
            );
        }
    }
}

fn logical_stream_model<'a>(
    protocol: DownstreamProtocol,
    event: &'a GoldenEvent,
) -> Option<&'a str> {
    match protocol {
        DownstreamProtocol::Openai => event.data.get("model").and_then(Value::as_str),
        DownstreamProtocol::Responses => event
            .data
            .pointer("/response/model")
            .and_then(Value::as_str),
        DownstreamProtocol::Anthropic => {
            event.data.pointer("/message/model").and_then(Value::as_str)
        }
        DownstreamProtocol::Gemini => None,
    }
}

fn assert_logical_stream_public_identity(
    protocol: DownstreamProtocol,
    events: &[GoldenEvent],
    alias: &str,
    case_name: &str,
) {
    let models = events
        .iter()
        .filter_map(|event| logical_stream_model(protocol, event))
        .collect::<Vec<_>>();
    if protocol == DownstreamProtocol::Gemini {
        assert!(models.is_empty(), "{case_name}: Gemini stream identity");
    } else {
        assert!(
            !models.is_empty(),
            "{case_name}: at least one standard stream model field"
        );
        assert!(
            models.iter().all(|model| *model == alias),
            "{case_name}: every standard stream model field uses the Logical name"
        );
    }
}

fn collect_model_fields(value: &Value, fields: &mut Vec<String>) {
    match value {
        Value::Array(values) => values
            .iter()
            .for_each(|value| collect_model_fields(value, fields)),
        Value::Object(values) => {
            if let Some(model) = values.get("model").and_then(Value::as_str) {
                fields.push(model.to_string());
            }
            values
                .values()
                .for_each(|value| collect_model_fields(value, fields));
        }
        _ => {}
    }
}

fn assert_safe_logical_error_body(body: &[u8], router: &RouterFixture) {
    let body = String::from_utf8_lossy(body);
    for private_fact in [&router.provider_key, &router.model_name, UPSTREAM_MODEL] {
        assert!(
            !body.contains(private_fact),
            "Logical public error must not disclose physical fact {private_fact}"
        );
    }
}

#[test]
fn logical_generation_matrix_covers_four_downstreams_and_four_upstream_wires() {
    let wire_fixtures = [
        ("openai", openai_target_fixtures()),
        ("responses", responses_target_fixtures()),
        ("anthropic", anthropic_target_fixtures()),
        ("gemini", gemini_target_fixtures()),
    ];

    for (wire_name, fixtures) in wire_fixtures {
        assert_eq!(fixtures.len(), 4, "{wire_name}: four downstream fixtures");
        for (downstream_name, fixture) in fixtures {
            for is_stream in [false, true] {
                let fixture = fixture.clone();
                let case_name = format!(
                    "logical-{wire_name}-{downstream_name}-{}",
                    if is_stream { "stream" } else { "finite" }
                );
                let runtime_name = case_name.clone();
                run_case(&case_name, move |context| async move {
                    let case_name = runtime_name;
                    let upstream = if is_stream {
                        TestUpstream::spawn(ScriptedReply::Sse {
                            events: fixture.stream.upstream_events.clone(),
                        })
                        .await
                    } else {
                        TestUpstream::spawn_json(
                            StatusCode::OK,
                            fixture.non_stream.upstream_response.clone(),
                        )
                        .await
                    };
                    let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                    let alias = format!(
                        "lm-{wire_name}-{downstream_name}-{}",
                        if is_stream { "s" } else { "f" }
                    );
                    let logical = create_logical_model(&router, &alias, true).await;
                    let downstream_request = if is_stream {
                        &fixture.stream.downstream_request
                    } else {
                        &fixture.request.downstream
                    };

                    let response = router
                        .send_requested_model(&fixture, is_stream, downstream_request, &alias)
                        .await;
                    assert_eq!(response.status(), StatusCode::OK, "{case_name}");
                    assert_no_public_transform_diagnostics(&response);
                    let request_id = assert_downstream_request_identity(&response);
                    let body = timeout(
                        WAIT_TIMEOUT,
                        axum::body::to_bytes(response.into_body(), usize::MAX),
                    )
                    .await
                    .unwrap_or_else(|_| panic!("{case_name}: downstream response timed out"))
                    .unwrap_or_else(|error| {
                        panic!("{case_name}: downstream response read failed: {error}")
                    });

                    if is_stream {
                        let events = parse_downstream_events(fixture.protocol, &body);
                        assert_eq!(
                            stream_text(fixture.protocol, &events),
                            "baseline pong",
                            "{case_name}: stream content"
                        );
                        assert_logical_stream_public_identity(
                            fixture.protocol,
                            &events,
                            &alias,
                            &case_name,
                        );
                    } else {
                        let body: Value = serde_json::from_slice(&body)
                            .unwrap_or_else(|error| panic!("{case_name}: JSON response: {error}"));
                        assert_eq!(
                            gemini_non_stream_text(fixture.protocol, &body),
                            Some("baseline pong"),
                            "{case_name}: finite content"
                        );
                        assert_logical_finite_public_identity(
                            fixture.protocol,
                            &body,
                            &alias,
                            &case_name,
                        );
                    }

                    let captured = upstream.requests().await;
                    assert_upstream(
                        &case_name,
                        &fixture,
                        &captured,
                        if is_stream {
                            &fixture.stream.upstream_path
                        } else {
                            &fixture.request.upstream_path
                        },
                        if is_stream {
                            fixture.stream.upstream_query.as_deref()
                        } else {
                            fixture.request.upstream_query.as_deref()
                        },
                        if is_stream {
                            &fixture.stream.upstream_request
                        } else {
                            &fixture.request.upstream
                        },
                        &router.requested_model(),
                        &request_id,
                    );
                    assert_eq!(captured.len(), 1, "{case_name}: no retry/fallback");

                    let record = router.wait_for_record(RequestRecordStatus::Success).await;
                    assert_request_record_common(&router, &fixture, &record);
                    assert_eq!(record.request_id, request_id, "{case_name}");
                    assert_eq!(record.requested_model_name.as_deref(), Some(alias.as_str()));
                    assert_eq!(
                        record.logical_model_id,
                        Some(logical.logical_model.id),
                        "{case_name}"
                    );
                    assert_eq!(
                        record.logical_model_revision,
                        Some(logical.logical_model.revision),
                        "{case_name}"
                    );
                    assert_eq!(record.model_id, Some(router.model_id), "{case_name}");
                    assert_eq!(
                        RequestRecordRepository::receipt_schema_version_for_test(
                            &router.app_state.database(),
                            &request_id,
                        )
                        .await
                        .expect("Logical matrix Evidence receipt should exist"),
                        12,
                        "{case_name}"
                    );

                    if wire_name == "anthropic" && downstream_name == "responses" && is_stream {
                        wait_for_artifact_success(&router.app_state, 4).await;
                        let upstream_artifact = read_artifact_identity(
                            &router.app_state,
                            &request_id,
                            ArtifactKindV4::UpstreamResponse,
                        )
                        .await;
                        let downstream_artifact = read_artifact_identity(
                            &router.app_state,
                            &request_id,
                            ArtifactKindV4::DownstreamResponse,
                        )
                        .await;
                        let mut upstream_models = Vec::new();
                        for event in parse_downstream_events(
                            DownstreamProtocol::Anthropic,
                            &upstream_artifact,
                        ) {
                            collect_model_fields(&event.data, &mut upstream_models);
                        }
                        let mut downstream_models = Vec::new();
                        for event in parse_downstream_events(
                            DownstreamProtocol::Responses,
                            &downstream_artifact,
                        ) {
                            collect_model_fields(&event.data, &mut downstream_models);
                        }
                        assert!(
                            !upstream_models.is_empty()
                                && upstream_models.iter().all(|model| model == UPSTREAM_MODEL),
                            "{case_name}: Upstream Artifact preserves physical identity"
                        );
                        assert!(
                            !downstream_models.is_empty()
                                && downstream_models.iter().all(|model| model == &alias),
                            "{case_name}: Downstream Artifact preserves public identity"
                        );
                    }

                    router.wait_for_api_key_lease_release().await;
                    upstream.shutdown().await;
                });
            }
        }
    }
}

#[test]
fn logical_finite_execution_keeps_physical_upstream_and_public_downstream_identity() {
    let fixture = openai_fixture();
    run_case("logical-finite-identity", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let created = create_logical_model(&router, LOGICAL_ALIAS, true).await;

        let response = router
            .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("logical response should be readable");
        let downstream: Value =
            serde_json::from_slice(&response_body).expect("logical response should be JSON");
        assert_eq!(downstream["model"], LOGICAL_ALIAS);

        let captured = upstream.requests().await;
        assert_eq!(
            captured.len(),
            1,
            "one Logical request must call upstream once"
        );
        let upstream_request: Value = serde_json::from_slice(&captured[0].body)
            .expect("materialized upstream request should be JSON");
        assert_eq!(upstream_request["model"], UPSTREAM_MODEL);

        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.requested_model_name.as_deref(), Some(LOGICAL_ALIAS));
        assert_eq!(
            record.base_requested_model_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(record.resolved_patch_suffix, None);
        assert_eq!(record.logical_model_id, Some(created.logical_model.id));
        assert_eq!(
            record.logical_model_name_snapshot.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(
            record.logical_model_revision,
            Some(created.logical_model.revision)
        );
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(
            RequestRecordRepository::receipt_schema_version_for_test(
                &router.app_state.database(),
                &record.request_id,
            )
            .await
            .expect("Evidence receipt should exist"),
            12
        );
        let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
            &router.app_state.database(),
            record.internal_record_id(),
        )
        .await
        .expect("Logical FREE UsageFact should load")
        .expect("a dispatched Logical FREE request must create one UsageFact");
        assert_eq!(usage.finality(), UsageFinality::Final);
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::NotBillable,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "logical-free-physical-rating",
        )
        .await;

        wait_for_artifact_success(&router.app_state, 4).await;
        let upstream_artifact = read_artifact_identity(
            &router.app_state,
            &request_id,
            ArtifactKindV4::UpstreamResponse,
        )
        .await;
        let downstream_artifact = read_artifact_identity(
            &router.app_state,
            &request_id,
            ArtifactKindV4::DownstreamResponse,
        )
        .await;
        let upstream_artifact: Value = serde_json::from_slice(&upstream_artifact)
            .expect("upstream response Artifact should be JSON");
        let downstream_artifact: Value = serde_json::from_slice(&downstream_artifact)
            .expect("downstream response Artifact should be JSON");
        assert_eq!(upstream_artifact["model"], UPSTREAM_MODEL);
        assert_eq!(downstream_artifact["model"], LOGICAL_ALIAS);

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn logical_utilities_resolve_one_physical_target_without_inventing_public_identity() {
    let embedding_fixture = openai_fixture();
    run_case("logical-embedding-utility", move |context| async move {
        let upstream_response = json!({
            "object": "list",
            "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2]}],
            "model": UPSTREAM_MODEL,
            "usage": {"prompt_tokens": 6, "total_tokens": 6}
        });
        let upstream = TestUpstream::spawn_json(StatusCode::OK, upstream_response.clone()).await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &embedding_fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        let logical = create_logical_model(&router, "public-embedding", true).await;
        let response = router
            .send_raw_post(
                "/openai/v1/embeddings".to_string(),
                json!({"model": "public-embedding", "input": ["hello", "world"]}),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Logical Embedding response should read");
        let response_body: Value = serde_json::from_slice(&response_body).unwrap();
        assert_eq!(
            response_body, upstream_response,
            "utility response model is not a standard generation identity field"
        );
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].path, "/v1/embeddings");
        let upstream_body: Value = serde_json::from_slice(&captured[0].body).unwrap();
        assert_eq!(upstream_body["model"], UPSTREAM_MODEL);

        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.operation, RequestOperation::Embedding);
        assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.model_kind, Some(ModelKind::Embedding));
        assert_eq!(
            RequestRecordRepository::receipt_schema_version_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap(),
            12
        );
        assert!(
            cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .unwrap()
            .is_some()
        );
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });

    let count_fixture = gemini_target_fixtures()
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == DownstreamProtocol::Gemini)
        .map(|(_, fixture)| fixture)
        .expect("Gemini CountTokens fixture");
    let count_golden = gemini_target_golden().count_tokens;
    run_case("logical-count-tokens-utility", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, count_golden.response.clone()).await;
        let router = RouterFixture::new(context, &count_fixture, &upstream.base_url).await;
        let logical = create_logical_model(&router, "public-token-count", true).await;
        let uri = format!(
            "/gemini/v1/models/public-token-count:countTokens?key={}",
            router.downstream_key
        );
        let response = router
            .send_raw_post(
                uri,
                count_golden.contents_request.clone(),
                DownstreamAuth::Bearer,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = canonical_request_id(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Logical CountTokens response should read");
        let response_body: Value = serde_json::from_slice(&response_body).unwrap();
        assert_eq!(response_body, count_golden.response);
        assert!(response_body.get("model").is_none());
        let captured = upstream.requests().await;
        assert_eq!(captured.len(), 1);
        assert_eq!(
            captured[0].path,
            format!("/v1beta/models/{UPSTREAM_MODEL}:countTokens")
        );

        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(record.operation, RequestOperation::CountTokens);
        assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(
            RequestRecordRepository::receipt_schema_version_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap(),
            12
        );
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::NotBillable,
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            "logical-count-tokens-physical-rating",
        )
        .await;
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn logical_metered_usage_cost_and_credit_remain_owned_by_the_physical_target() {
    let fixture = openai_fixture();
    run_case(
        "logical-metered-physical-facts",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let logical = create_logical_model(&router, "public-metered", true).await;
            let credit_before = configure_metered_ready_router(&router).await;

            let response = router
                .send_requested_model(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    "public-metered",
                )
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Logical metered response should read");
            assert_eq!(upstream.requests().await.len(), 1);

            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, Some(router.model_id));
            let usage = cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                record.internal_record_id(),
            )
            .await
            .expect("Logical METERED UsageFact should load")
            .expect("Logical METERED request must have one UsageFact");
            assert_eq!(usage.finality(), UsageFinality::Final);
            let cost =
                CostFactRepository::load(&router.app_state.database(), record.internal_record_id())
                    .await
                    .expect("Logical METERED CostFact should load")
                    .expect("Logical METERED request must have one CostFact");
            assert!(matches!(
                cost.fact.status(),
                RatingStatus::Rated | RatingStatus::PartiallyRated
            ));
            let analysis = CostAnalysisRepository::load_projection(
                &router.app_state.database(),
                record.internal_record_id(),
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .expect("Logical METERED Cost Analysis projection");
            assert_eq!(analysis.parent.model_id, Some(router.model_id));
            assert_metered_terminal_settlement_applied(&router, &record, &credit_before).await;
            assert_eq!(
                CreditAccountRepository::list_transactions(
                    &router.app_state.database(),
                    credit_before.id,
                    None,
                    10,
                )
                .await
                .unwrap()
                .items
                .iter()
                .filter(|transaction| {
                    transaction.kind == cyder_domain::enums::CreditTransactionKind::CostDebit
                })
                .count(),
                1,
                "Logical request must create exactly one physical Cost debit"
            );

            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn logical_pre_dispatch_fault_matrix_keeps_safe_evidence_and_zero_upstream_calls() {
    let kind_fixture = openai_fixture();
    run_case("logical-kind-mismatch", move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            kind_fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new_with_model_kind(
            context,
            &kind_fixture,
            &upstream.base_url,
            ModelKind::Embedding,
        )
        .await;
        let logical = create_logical_model(&router, "public-wrong-kind", true).await;
        let response = router
            .send_requested_model(
                &kind_fixture,
                false,
                &kind_fixture.request.downstream,
                "public-wrong-kind",
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_safe_logical_error_body(&body, &router);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .unwrap();
        assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(record.model_id, None);
        assert_eq!(record.model_kind, None);
        assert_eq!(record.terminal_stage, ExecutionStage::Capability);
        upstream.shutdown().await;
    });

    let disabled_fixture = openai_fixture();
    run_case(
        "logical-disabled-physical-target",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                disabled_fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &disabled_fixture, &upstream.base_url).await;
            let logical = create_logical_model(&router, "public-disabled-target", true).await;
            cyder_database::model::ModelRepository::update(
                &router.app_state.database(),
                router.model_id,
                &UpdateModelData {
                    model_name: None,
                    real_model_name: None,
                    billing_mode: None,
                    is_enabled: Some(false),
                },
            )
            .await
            .unwrap();
            router
                .app_state
                .catalog()
                .invalidate_model(router.model_id, None)
                .await
                .unwrap();
            let response = router
                .send_requested_model(
                    &disabled_fixture,
                    false,
                    &disabled_fixture.request.downstream,
                    "public-disabled-target",
                )
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_safe_logical_error_body(&body, &router);
            assert!(upstream.requests().await.is_empty());
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap();
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, None);
            assert_eq!(record.terminal_stage, ExecutionStage::Capability);
            upstream.shutdown().await;
        },
    );

    let source_fixture = openai_fixture();
    run_case("logical-invalid-source", move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            source_fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new(context, &source_fixture, &upstream.base_url).await;
        let logical = create_logical_model(&router, "public-invalid-source", true).await;
        router
            .update_source_operation(UpdateUpstreamSourceData {
                chat_completions_path_override: Some(Some("../chat".to_string())),
                updated_at: chrono::Utc::now().timestamp_millis(),
                ..UpdateUpstreamSourceData::test_defaults()
            })
            .await;
        let response = router
            .send_requested_model(
                &source_fixture,
                false,
                &source_fixture.request.downstream,
                "public-invalid-source",
            )
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_safe_logical_error_body(&body, &router);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .unwrap();
        assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.terminal_stage, ExecutionStage::Materialize);
        upstream.shutdown().await;
    });

    let invariant_fixture = openai_fixture();
    run_case("logical-catalog-invariant", move |context| async move {
        let database = context.clone();
        let upstream = TestUpstream::spawn_json(
            StatusCode::OK,
            invariant_fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new(context, &invariant_fixture, &upstream.base_url).await;
        let logical = create_logical_model(&router, "public-invariant", true).await;
        let fence = router
            .app_state
            .catalog()
            .begin_logical_catalog_mutation()
            .await;
        database
            .execute_unbounded_fixture_batch(format!(
                "UPDATE logical_model SET model_kind = 'EMBEDDING' WHERE id = {};",
                logical.logical_model.id
            ))
            .await;
        assert!(
            router
                .app_state
                .catalog()
                .finish_logical_catalog_mutation_committed(
                    fence,
                    logical.logical_model.id,
                    logical.logical_model.revision,
                )
                .await
                .is_err()
        );
        let response = router
            .send_requested_model(
                &invariant_fixture,
                false,
                &invariant_fixture.request.downstream,
                "public-invariant",
            )
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let request_id = assert_downstream_request_identity(&response);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_safe_logical_error_body(&body, &router);
        assert!(upstream.requests().await.is_empty());
        router.app_state.flush_request_records().await;
        let record =
            RequestRecordRepository::get_by_request_id(&router.app_state.database(), &request_id)
                .await
                .unwrap();
        assert_eq!(record.logical_model_id, None);
        assert_eq!(record.model_id, None);
        assert_eq!(record.terminal_stage, ExecutionStage::Capability);
        database
            .execute_unbounded_fixture_batch(format!(
                "UPDATE logical_model SET model_kind = 'CHAT' WHERE id = {};",
                logical.logical_model.id
            ))
            .await;
        assert!(
            router
                .app_state
                .catalog()
                .get_logical_model_by_name("public-invariant")
                .await
                .unwrap()
                .is_some()
        );
        upstream.shutdown().await;
    });
}

#[test]
fn logical_execution_fails_closed_during_catalog_mutation_and_recovers() {
    let fixture = openai_fixture();
    run_case(
        "logical-execution-catalog-fence",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let logical = create_logical_model(&router, LOGICAL_ALIAS, true).await;
            let fence = router
                .app_state
                .catalog()
                .begin_logical_catalog_mutation()
                .await;

            let blocked = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
                .await;
            assert_eq!(blocked.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let blocked_id = assert_downstream_request_identity(&blocked);
            let body = axum::body::to_bytes(blocked.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_safe_logical_error_body(&body, &router);
            assert!(upstream.requests().await.is_empty());
            router.app_state.flush_request_records().await;
            let blocked_record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &blocked_id,
            )
            .await
            .unwrap();
            assert_eq!(blocked_record.logical_model_id, None);
            assert_eq!(blocked_record.model_id, None);
            assert_eq!(blocked_record.terminal_stage, ExecutionStage::Capability);

            router
                .app_state
                .catalog()
                .finish_logical_catalog_mutation_noop(fence)
                .await;
            let recovered = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
                .await;
            assert_eq!(recovered.status(), StatusCode::OK);
            axum::body::to_bytes(recovered.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(upstream.requests().await.len(), 1);
            let record = router.wait_for_record(RequestRecordStatus::Success).await;
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, Some(router.model_id));
            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
}

#[test]
fn logical_upstream_failure_dispatches_once_and_keeps_frozen_identity() {
    let fixture = openai_fixture();
    run_case("logical-upstream-failure", move |context| async move {
        let upstream = TestUpstream::spawn_json(
            StatusCode::from_u16(fixture.error.upstream_status).unwrap(),
            fixture.error.upstream_response.clone(),
        )
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let created = create_logical_model(&router, LOGICAL_ALIAS, true).await;

        let response = router
            .send_requested_model(
                &fixture,
                false,
                &fixture.error.downstream_request,
                LOGICAL_ALIAS,
            )
            .await;
        assert_eq!(response.status().as_u16(), fixture.error.downstream_status);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("logical upstream error response should be readable");
        assert_eq!(upstream.requests().await.len(), 1);

        let record = router.wait_for_record(RequestRecordStatus::Error).await;
        assert_eq!(record.logical_model_id, Some(created.logical_model.id));
        assert_eq!(
            record.logical_model_name_snapshot.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(
            record.logical_model_revision,
            Some(created.logical_model.revision)
        );
        assert_eq!(record.model_id, Some(router.model_id));

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn logical_cancellation_closes_the_only_upstream_call() {
    let fixture = openai_fixture();
    run_case("logical-cancellation", move |context| async move {
        let dropped = Arc::new(DropSignal::default());
        let upstream = TestUpstream::spawn(ScriptedReply::HangingBody {
            content_type: "application/json".to_string(),
            first_chunk: br#"{"id":"partial""#.to_vec(),
            dropped: Arc::clone(&dropped),
        })
        .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        let created = create_logical_model(&router, LOGICAL_ALIAS, true).await;
        let cancellation = ProxyCancellationContext::new();
        let cancellation_trigger = cancellation.clone();
        let captured = Arc::clone(&upstream.captured);
        let cancel_task = tokio::spawn(async move {
            let deadline = Instant::now() + WAIT_TIMEOUT;
            loop {
                if !captured.lock().await.is_empty() {
                    cancellation_trigger.cancel_now("logical client disconnected");
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "Logical request should reach upstream before cancellation"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });

        let response = timeout(
            WAIT_TIMEOUT,
            router.send_requested_model_with_cancellation(
                &fixture,
                false,
                &fixture.request.downstream,
                LOGICAL_ALIAS,
                cancellation,
            ),
        )
        .await
        .expect("cancelled Logical request should finish");
        cancel_task.await.expect("cancellation trigger should join");
        assert_eq!(response.status().as_u16(), 499);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("logical cancellation response should be readable");
        dropped.wait().await;
        assert_eq!(upstream.requests().await.len(), 1);

        let record = router.wait_for_record(RequestRecordStatus::Cancelled).await;
        assert_eq!(record.logical_model_id, Some(created.logical_model.id));
        assert_eq!(
            record.logical_model_name_snapshot.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.downstream_http_status, Some(499));

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn logical_acl_is_independent_from_physical_acl_and_freezes_denied_evidence() {
    let fixture = openai_fixture();
    run_case("logical-acl-independent", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new_with_default_action(
            context,
            &fixture,
            &upstream.base_url,
            Action::Deny,
        )
        .await;
        let created = create_logical_model(&router, LOGICAL_ALIAS, true).await;

        replace_acl(
            &router,
            vec![acl_rule(
                Action::Allow,
                RuleScope::Model,
                Some(router.provider_id),
                Some(router.model_id),
                None,
                1,
            )],
        )
        .await;
        let denied = router
            .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
            .await;
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        axum::body::to_bytes(denied.into_body(), usize::MAX)
            .await
            .expect("Logical ACL denial should be readable");
        let denied_record = router
            .wait_for_record_without_source(RequestRecordStatus::Error)
            .await;
        assert_eq!(
            denied_record.error_code.as_deref(),
            Some("permission_error")
        );
        assert_eq!(denied_record.terminal_stage, ExecutionStage::Governance);
        assert_eq!(
            denied_record.logical_model_id,
            Some(created.logical_model.id)
        );
        assert_eq!(denied_record.model_id, None);
        assert!(upstream.requests().await.is_empty());

        replace_acl(
            &router,
            vec![
                acl_rule(
                    Action::Deny,
                    RuleScope::Model,
                    Some(router.provider_id),
                    Some(router.model_id),
                    None,
                    1,
                ),
                acl_rule(
                    Action::Allow,
                    RuleScope::LogicalModel,
                    None,
                    None,
                    Some(created.logical_model.id),
                    2,
                ),
            ],
        )
        .await;
        let allowed = router
            .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
            .await;
        assert_eq!(allowed.status(), StatusCode::OK);
        axum::body::to_bytes(allowed.into_body(), usize::MAX)
            .await
            .expect("Logical ACL allowed response should be readable");
        let allowed_record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(
            allowed_record.logical_model_id,
            Some(created.logical_model.id)
        );
        assert_eq!(allowed_record.model_id, Some(router.model_id));
        assert_eq!(upstream.requests().await.len(), 1);

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn unknown_and_disabled_logical_names_fail_before_dispatch_with_distinct_snapshots() {
    let fixture = openai_fixture();
    run_case("logical-unknown-disabled", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;

        let unknown = router
            .send_requested_model(&fixture, false, &fixture.request.downstream, "unknown-chat")
            .await;
        assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
        axum::body::to_bytes(unknown.into_body(), usize::MAX)
            .await
            .expect("unknown Logical response should be readable");
        let unknown_record = router
            .wait_for_record_without_source(RequestRecordStatus::Error)
            .await;
        assert_eq!(
            unknown_record.error_code.as_deref(),
            Some("unsupported_capability_error")
        );
        assert_eq!(unknown_record.terminal_stage, ExecutionStage::Capability);
        assert_eq!(unknown_record.logical_model_id, None);

        let disabled = create_logical_model(&router, "disabled-chat", false).await;
        let response = router
            .send_requested_model(
                &fixture,
                false,
                &fixture.request.downstream,
                "disabled-chat",
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("disabled Logical response should be readable");
        let disabled_record = router
            .wait_for_record_without_source(RequestRecordStatus::Error)
            .await;
        assert_eq!(
            disabled_record.error_code.as_deref(),
            Some("unsupported_capability_error")
        );
        assert_eq!(
            disabled_record.logical_model_id,
            Some(disabled.logical_model.id)
        );
        assert_eq!(
            disabled_record.logical_model_name_snapshot.as_deref(),
            Some("disabled-chat")
        );
        assert_eq!(disabled_record.model_id, None);
        assert!(upstream.requests().await.is_empty());

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn logical_models_list_surfaces_use_public_shapes_without_upstream_dispatch() {
    let fixture = openai_fixture();
    run_case("logical-models-list-shapes", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        create_logical_model(&router, LOGICAL_ALIAS, true).await;

        for (path, auth, protocol) in [
            (
                "/openai/v1/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Openai,
            ),
            (
                "/responses/v1/models",
                DownstreamAuth::Bearer,
                DownstreamProtocol::Responses,
            ),
            (
                "/anthropic/v1/models",
                DownstreamAuth::XApiKey,
                DownstreamProtocol::Anthropic,
            ),
            (
                "/gemini/v1beta/models",
                DownstreamAuth::GeminiQuery,
                DownstreamProtocol::Gemini,
            ),
        ] {
            let response = router.send_models(path, auth).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("Logical Models List response should be readable");
            let body: Value =
                serde_json::from_slice(&body).expect("Logical Models List should be JSON");
            if protocol == DownstreamProtocol::Gemini {
                assert!(
                    body["models"]
                        .as_array()
                        .unwrap()
                        .contains(&json!({"name": format!("models/{LOGICAL_ALIAS}")})),
                    "{path}"
                );
            } else {
                let logical = body["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|item| item["id"] == LOGICAL_ALIAS)
                    .unwrap_or_else(|| panic!("{path} should expose the Logical Model"));
                assert_eq!(
                    logical,
                    &json!({
                        "id": LOGICAL_ALIAS,
                        "object": "model",
                        "owned_by": "cyder"
                    }),
                    "{path}"
                );
            }
        }

        assert!(upstream.requests().await.is_empty());
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn models_list_fails_closed_while_logical_catalog_is_mutating() {
    let fixture = openai_fixture();
    run_case("logical-models-list-fence", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        create_logical_model(&router, LOGICAL_ALIAS, true).await;

        let fence = router
            .app_state
            .catalog()
            .begin_logical_catalog_mutation()
            .await;
        let response = router
            .send_models("/openai/v1/models", DownstreamAuth::Bearer)
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("fail-closed Models List response should be readable");
        router
            .app_state
            .catalog()
            .finish_logical_catalog_mutation_noop(fence)
            .await;

        let recovered = router
            .send_models("/openai/v1/models", DownstreamAuth::Bearer)
            .await;
        assert_eq!(recovered.status(), StatusCode::OK);
        axum::body::to_bytes(recovered.into_body(), usize::MAX)
            .await
            .expect("recovered Models List response should be readable");
        assert!(upstream.requests().await.is_empty());

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}
