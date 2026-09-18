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

fn fixture_for_downstream(
    fixtures: Vec<(&'static str, DirectExecutionFixture)>,
    protocol: DownstreamProtocol,
) -> (&'static str, DirectExecutionFixture) {
    fixtures
        .into_iter()
        .find(|(_, fixture)| fixture.protocol == protocol)
        .expect("wire fixture should include every downstream protocol")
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

fn suffix_patch_input(
    provider_id: i64,
    model_id: Option<i64>,
    suffix: &str,
    enabled: bool,
    target: &str,
) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id,
        suffix: Some(suffix.to_string()),
        enabled,
        expose_in_models: enabled,
        rules: enabled
            .then(|| {
                vec![RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Body,
                    target: target.to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(Some(json!(0.125))),
                    description: Some("R5.3 Logical suffix execution regression".to_string()),
                }]
            })
            .unwrap_or_default(),
    }
}

fn suffix_header_patch_input(
    provider_id: i64,
    request_contract: ApiRequestContractId,
    suffix: &str,
) -> RequestPatchVariantInput {
    let mut input = suffix_header_patch_input_with_visibility(provider_id, suffix, true, "enabled");
    input.request_contract = request_contract;
    input
}

fn suffix_header_patch_input_with_visibility(
    provider_id: i64,
    suffix: &str,
    expose_in_models: bool,
    value: &str,
) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: Some(suffix.to_string()),
        enabled: true,
        expose_in_models,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Header,
            target: "x-r53-logical-suffix".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(json!(value))),
            description: Some("R5.3 cross-wire public identity regression".to_string()),
        }],
    }
}

async fn create_registry_only_suffix_contract(router: &RouterFixture, suffix: &str) -> i64 {
    let input = RequestPatchVariantInput {
        provider_id: router.provider_id,
        request_contract: ApiRequestContractId::AnthropicMessages,
        model_id: None,
        suffix: Some(suffix.to_string()),
        enabled: true,
        expose_in_models: true,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(json!(0.125))),
            description: Some("contract-isolated registry suffix".to_string()),
        }],
    };
    router
        .app_state
        .admin()
        .request_patch
        .create_variant(router.provider_id, None, input)
        .await
        .expect("registry-only contract suffix should create");
    router.provider_id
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
    let api_key = cyder_database::api_key::ApiKeyRepository::get_by_id(
        &router.app_state.database(),
        router.downstream_api_key_id,
    )
    .await
    .expect("API Key ACL fixture should load the current revision");
    router
        .app_state
        .admin()
        .api_key
        .update_api_key(
            router.downstream_api_key_id,
            UpdateApiKeyMetadataPayload {
                expected_revision: api_key.revision,
                acl_rules: Some(rules),
                ..Default::default()
            },
        )
        .await
        .expect("API Key ACL fixture should update");
}

async fn set_model_execution_flags(
    router: &RouterFixture,
    is_enabled: Option<bool>,
    is_direct_access_enabled: Option<bool>,
) {
    router
        .update_model_runtime_fields(None, is_enabled, is_direct_access_enabled)
        .await
        .expect("Model execution-flag mutation should publish through the Models Catalog fence");
}

async fn set_direct_access(router: &RouterFixture, is_direct_access_enabled: bool) {
    set_model_execution_flags(router, None, Some(is_direct_access_enabled)).await;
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

fn listed_model_ids(protocol: DownstreamProtocol, body: &Value) -> Vec<String> {
    match protocol {
        DownstreamProtocol::Gemini => body["models"]
            .as_array()
            .expect("Gemini Models List array")
            .iter()
            .filter_map(|item| item["name"].as_str())
            .map(|name| name.strip_prefix("models/").unwrap_or(name).to_string())
            .collect(),
        _ => body["data"]
            .as_array()
            .expect("standard Models List array")
            .iter()
            .filter_map(|item| item["id"].as_str().map(str::to_string))
            .collect(),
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
                        record.logical_model_version_no,
                        Some(logical.logical_model.revision + 1),
                        "{case_name}"
                    );
                    assert_eq!(record.model_id, Some(router.model_id), "{case_name}");
                    assert_eq!(
                        RequestRecordRepository::evidence_schema_version_for_test(
                            &router.app_state.database(),
                            &request_id,
                        )
                        .await
                        .expect("Logical matrix Evidence receipt should exist"),
                        15,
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
fn r53_logical_suffix_same_and_cross_wire_responses_use_the_full_public_identity() {
    let cases = [
        (
            "openai",
            fixture_for_downstream(openai_target_fixtures(), DownstreamProtocol::Openai),
        ),
        (
            "responses",
            fixture_for_downstream(responses_target_fixtures(), DownstreamProtocol::Anthropic),
        ),
        (
            "anthropic",
            fixture_for_downstream(anthropic_target_fixtures(), DownstreamProtocol::Gemini),
        ),
        (
            "gemini",
            fixture_for_downstream(gemini_target_fixtures(), DownstreamProtocol::Responses),
        ),
    ];

    for (wire_name, (downstream_name, fixture)) in cases {
        for is_stream in [false, true] {
            let fixture = fixture.clone();
            let case_name = format!(
                "r53-logical-suffix-{wire_name}-{downstream_name}-{}",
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
                router
                    .app_state
                    .admin()
                    .request_patch
                    .create_variant(
                        router.provider_id,
                        None,
                        suffix_header_patch_input(
                            router.provider_id,
                            router.request_contract,
                            "fast",
                        ),
                    )
                    .await
                    .expect("cross-wire Logical suffix should create");
                let base_alias = format!("lm-r53-{wire_name}-{downstream_name}");
                let derived_alias = format!("{base_alias}-fast");
                let logical = create_logical_model(&router, &base_alias, true).await;
                let downstream_request = if is_stream {
                    &fixture.stream.downstream_request
                } else {
                    &fixture.request.downstream
                };

                let response = router
                    .send_requested_model(&fixture, is_stream, downstream_request, &derived_alias)
                    .await;
                let status = response.status();
                let request_id = assert_downstream_request_identity(&response);
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap_or_else(|error| panic!("{case_name}: response read failed: {error}"));
                if status != StatusCode::OK {
                    router.app_state.flush_request_records().await;
                    let record = RequestRecordRepository::get_by_request_id(
                        &router.app_state.database(),
                        &request_id,
                    )
                    .await
                    .unwrap();
                    panic!(
                        "{case_name}: status {status}, body {}, record {record:?}",
                        String::from_utf8_lossy(&body)
                    );
                }
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "{case_name}: {}",
                    String::from_utf8_lossy(&body)
                );
                if is_stream {
                    let events = parse_downstream_events(fixture.protocol, &body);
                    assert_eq!(stream_text(fixture.protocol, &events), "baseline pong");
                    assert_logical_stream_public_identity(
                        fixture.protocol,
                        &events,
                        &derived_alias,
                        &case_name,
                    );
                } else {
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(
                        gemini_non_stream_text(fixture.protocol, &body),
                        Some("baseline pong")
                    );
                    assert_logical_finite_public_identity(
                        fixture.protocol,
                        &body,
                        &derived_alias,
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
                assert_eq!(
                    captured[0]
                        .headers
                        .get("x-r53-logical-suffix")
                        .and_then(|value| value.to_str().ok()),
                    Some("enabled")
                );

                let record = router.wait_for_record(RequestRecordStatus::Success).await;
                assert_request_record_common(&router, &fixture, &record);
                assert_eq!(
                    record.requested_model_name.as_deref(),
                    Some(derived_alias.as_str())
                );
                assert_eq!(
                    record.base_requested_model_name.as_deref(),
                    Some(base_alias.as_str())
                );
                assert_eq!(record.resolved_patch_suffix.as_deref(), Some("fast"));
                assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
                assert_eq!(
                    record.logical_model_version_no,
                    Some(logical.logical_model.revision + 1)
                );

                if wire_name == "responses" && is_stream {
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
                    for event in
                        parse_downstream_events(DownstreamProtocol::Responses, &upstream_artifact)
                    {
                        collect_model_fields(&event.data, &mut upstream_models);
                    }
                    let mut downstream_models = Vec::new();
                    for event in parse_downstream_events(fixture.protocol, &downstream_artifact) {
                        collect_model_fields(&event.data, &mut downstream_models);
                    }
                    assert!(
                        !upstream_models.is_empty()
                            && upstream_models.iter().all(|model| model == UPSTREAM_MODEL)
                    );
                    assert!(
                        !downstream_models.is_empty()
                            && downstream_models
                                .iter()
                                .all(|model| model == &derived_alias)
                    );
                }

                router.wait_for_api_key_lease_release().await;
                upstream.shutdown().await;
            });
        }
    }
}

#[test]
fn r53_logical_suffix_exposure_changes_directory_not_exact_execution_and_disabled_target_closes() {
    let fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-exposure-runtime",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            let variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_header_patch_input_with_visibility(
                        router.provider_id,
                        "fast",
                        false,
                        "hidden",
                    ),
                )
                .await
                .expect("hidden Logical suffix should create");
            let logical = create_logical_model(&router, LOGICAL_ALIAS, true).await;
            let derived_name = format!("{LOGICAL_ALIAS}-fast");

            let hidden_list = router
                .send_models("/openai/v1/models", DownstreamAuth::Bearer)
                .await;
            assert_eq!(hidden_list.status(), StatusCode::OK);
            let hidden_list: Value = serde_json::from_slice(
                &axum::body::to_bytes(hidden_list.into_body(), usize::MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            let hidden_ids = listed_model_ids(DownstreamProtocol::Openai, &hidden_list);
            assert!(hidden_ids.contains(&LOGICAL_ALIAS.to_string()));
            assert!(!hidden_ids.contains(&derived_name));
            assert!(upstream.requests().await.is_empty());

            let hidden_execution = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
                .await;
            assert_eq!(hidden_execution.status(), StatusCode::OK);
            let hidden_request_id = canonical_request_id(&hidden_execution);
            axum::body::to_bytes(hidden_execution.into_body(), usize::MAX)
                .await
                .unwrap();
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1);
            assert_eq!(
                captured[0]
                    .headers
                    .get("x-r53-logical-suffix")
                    .and_then(|value| value.to_str().ok()),
                Some("hidden")
            );
            router.app_state.flush_request_records().await;
            let hidden_record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &hidden_request_id,
            )
            .await
            .unwrap();
            assert_eq!(
                hidden_record.requested_model_name.as_deref(),
                Some(derived_name.as_str())
            );
            assert_eq!(
                hidden_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(hidden_record.resolved_patch_suffix.as_deref(), Some("fast"));
            assert_eq!(
                hidden_record.logical_model_id,
                Some(logical.logical_model.id)
            );
            assert_eq!(hidden_record.model_id, Some(router.model_id));
            assert_eq!(hidden_record.provider_id, Some(router.provider_id));
            router.wait_for_api_key_lease_release().await;

            let visible_variant = router
                .app_state
                .admin()
                .request_patch
                .replace_variant(
                    router.provider_id,
                    None,
                    variant.variant.id,
                    suffix_header_patch_input_with_visibility(
                        router.provider_id,
                        "fast",
                        true,
                        "visible",
                    ),
                )
                .await
                .expect("exposure-only update should publish without changing the Registry family");
            assert_eq!(visible_variant.variant.id, variant.variant.id);

            let visible_list = router
                .send_models("/openai/v1/models", DownstreamAuth::Bearer)
                .await;
            assert_eq!(visible_list.status(), StatusCode::OK);
            let visible_list: Value = serde_json::from_slice(
                &axum::body::to_bytes(visible_list.into_body(), usize::MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            let visible_ids = listed_model_ids(DownstreamProtocol::Openai, &visible_list);
            assert_eq!(
                visible_ids.iter().filter(|id| **id == derived_name).count(),
                1
            );

            let visible_execution = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
                .await;
            assert_eq!(visible_execution.status(), StatusCode::OK);
            axum::body::to_bytes(visible_execution.into_body(), usize::MAX)
                .await
                .unwrap();
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 2);
            assert_eq!(
                captured[1]
                    .headers
                    .get("x-r53-logical-suffix")
                    .and_then(|value| value.to_str().ok()),
                Some("visible")
            );
            router.wait_for_api_key_lease_release().await;
            router.app_state.flush_request_records().await;

            set_model_execution_flags(&router, Some(false), None).await;
            let disabled = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
                .await;
            assert_eq!(disabled.status(), StatusCode::BAD_REQUEST);
            let disabled_request_id = canonical_request_id(&disabled);
            axum::body::to_bytes(disabled.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(upstream.requests().await.len(), 2);
            router.app_state.flush_request_records().await;
            let disabled_record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &disabled_request_id,
            )
            .await
            .unwrap();
            assert_eq!(
                disabled_record.requested_model_name.as_deref(),
                Some(derived_name.as_str())
            );
            assert_eq!(
                disabled_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(
                disabled_record.resolved_patch_suffix.as_deref(),
                Some("fast")
            );
            assert_eq!(
                disabled_record.logical_model_id,
                Some(logical.logical_model.id)
            );
            assert_eq!(disabled_record.model_id, None);
            assert_eq!(disabled_record.provider_id, None);
            assert_eq!(disabled_record.terminal_stage, ExecutionStage::Capability);

            upstream.shutdown().await;
        },
    );
}

#[test]
fn r53_logical_suffix_inflight_plan_keeps_old_patch_and_new_request_observes_mutation() {
    let fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-inflight-mutation",
        move |context| async move {
            let (upstream, reply_gate) = TestUpstream::spawn_gated_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
            let initial_variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_header_patch_input_with_visibility(
                        router.provider_id,
                        "fast",
                        true,
                        "version-one",
                    ),
                )
                .await
                .unwrap();
            let logical = create_logical_model(&router, LOGICAL_ALIAS, true).await;
            let derived_name = format!("{LOGICAL_ALIAS}-fast");

            let in_flight_router = Arc::clone(&router);
            let in_flight_fixture = fixture.clone();
            let in_flight_name = derived_name.clone();
            let in_flight = tokio::spawn(async move {
                let response = in_flight_router
                    .send_requested_model(
                        &in_flight_fixture,
                        false,
                        &in_flight_fixture.request.downstream,
                        &in_flight_name,
                    )
                    .await;
                let request_id = canonical_request_id(&response);
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, request_id, body)
            });
            reply_gate.wait_arrived().await;
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 1);
            assert_eq!(
                captured[0]
                    .headers
                    .get("x-r53-logical-suffix")
                    .and_then(|value| value.to_str().ok()),
                Some("version-one")
            );

            let updated_variant = router
                .app_state
                .admin()
                .request_patch
                .replace_variant(
                    router.provider_id,
                    None,
                    initial_variant.variant.id,
                    suffix_header_patch_input_with_visibility(
                        router.provider_id,
                        "fast",
                        true,
                        "version-two",
                    ),
                )
                .await
                .expect("family-unchanged Patch update should publish while request is in flight");
            assert_eq!(updated_variant.variant.id, initial_variant.variant.id);
            assert_ne!(
                updated_variant.rules[0].version_id,
                initial_variant.rules[0].version_id
            );

            reply_gate.release();
            let (first_status, first_request_id, first_body) = in_flight.await.unwrap();
            assert_eq!(first_status, StatusCode::OK);
            let first_body: Value = serde_json::from_slice(&first_body).unwrap();
            assert_eq!(first_body["model"], derived_name);
            router.wait_for_api_key_lease_release().await;

            let second = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
                .await;
            assert_eq!(second.status(), StatusCode::OK);
            let second_request_id = canonical_request_id(&second);
            let second_body: Value = serde_json::from_slice(
                &axum::body::to_bytes(second.into_body(), usize::MAX)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(second_body["model"], derived_name);
            let captured = upstream.requests().await;
            assert_eq!(captured.len(), 2, "each request dispatches exactly once");
            assert_eq!(
                captured[1]
                    .headers
                    .get("x-r53-logical-suffix")
                    .and_then(|value| value.to_str().ok()),
                Some("version-two")
            );
            router.wait_for_api_key_lease_release().await;

            router.app_state.flush_request_records().await;
            for request_id in [&first_request_id, &second_request_id] {
                let record = RequestRecordRepository::get_by_request_id(
                    &router.app_state.database(),
                    request_id,
                )
                .await
                .unwrap();
                assert_eq!(
                    record.requested_model_name.as_deref(),
                    Some(derived_name.as_str())
                );
                assert_eq!(
                    record.base_requested_model_name.as_deref(),
                    Some(LOGICAL_ALIAS)
                );
                assert_eq!(record.resolved_patch_suffix.as_deref(), Some("fast"));
                assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
                assert_eq!(
                    record.logical_model_version_no,
                    Some(logical.logical_model.revision + 1)
                );
                assert_eq!(record.model_id, Some(router.model_id));
                assert_eq!(record.provider_id, Some(router.provider_id));
                assert_eq!(
                    RequestRecordRepository::evidence_schema_version_for_test(
                        &router.app_state.database(),
                        request_id,
                    )
                    .await
                    .unwrap(),
                    15
                );
            }
            let first_diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &first_request_id,
            )
            .await
            .unwrap();
            let second_diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &second_request_id,
            )
            .await
            .unwrap();
            assert_eq!(first_diagnostics.patch_evaluations.len(), 1);
            assert_eq!(second_diagnostics.patch_evaluations.len(), 1);
            assert!(first_diagnostics.patch_evaluations[0].executable);
            assert!(second_diagnostics.patch_evaluations[0].executable);
            assert_eq!(first_diagnostics.patch_rules.len(), 1);
            assert_eq!(second_diagnostics.patch_rules.len(), 1);
            assert_eq!(
                first_diagnostics.patch_rules[0].version_id,
                initial_variant.rules[0].version_id
            );
            assert_eq!(
                second_diagnostics.patch_rules[0].version_id,
                updated_variant.rules[0].version_id
            );
            assert_eq!(first_diagnostics.patch_rules[0].rule_ordinal, 1);
            assert_eq!(second_diagnostics.patch_rules[0].rule_ordinal, 1);

            upstream.shutdown().await;
        },
    );
}

#[test]
fn closed_direct_access_blocks_four_protocol_base_and_suffix_before_upstream_but_logical_runs() {
    for (downstream_name, fixture) in openai_target_fixtures() {
        let case_name = format!("r52-direct-boundary-{downstream_name}");
        let runtime_name = case_name.clone();
        run_case(&case_name, move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    RequestPatchVariantInput {
                        provider_id: router.provider_id,
                        request_contract: router.request_contract,
                        model_id: None,
                        suffix: Some("fast".to_string()),
                        enabled: true,
                        expose_in_models: true,
                        rules: vec![RequestPatchRuleInput {
                            placement: RequestPatchPlacement::Body,
                            target: "/temperature".to_string(),
                            operation: RequestPatchOperation::Set,
                            value_json: Some(Some(json!(0.2))),
                            description: Some("R5.2 direct boundary regression".to_string()),
                        }],
                    },
                )
                .await
                .expect("physical suffix should create");
            create_logical_model(&router, LOGICAL_ALIAS, true).await;
            set_direct_access(&router, false).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            for requested_name in [
                router.requested_model(),
                format!("{}-fast", router.requested_model()),
            ] {
                let response = router
                    .send_requested_model(
                        &fixture,
                        false,
                        &fixture.request.downstream,
                        &requested_name,
                    )
                    .await;
                assert_eq!(
                    response.status(),
                    StatusCode::BAD_REQUEST,
                    "{runtime_name}: closed direct family {requested_name}"
                );
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .expect("closed direct response should be readable");
            }
            assert!(upstream.requests().await.is_empty(), "{runtime_name}");
            assert_eq!(
                router.app_state.secret_encryption().decrypt_call_count(),
                0,
                "{runtime_name}: direct rejection must precede provider credentials"
            );

            let logical_response = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
                .await;
            assert_eq!(logical_response.status(), StatusCode::OK, "{runtime_name}");
            axum::body::to_bytes(logical_response.into_body(), usize::MAX)
                .await
                .expect("Logical response should be readable");
            assert_eq!(upstream.requests().await.len(), 1, "{runtime_name}");

            set_direct_access(&router, true).await;
            let reopened = router
                .send_requested_model(
                    &fixture,
                    false,
                    &fixture.request.downstream,
                    &router.requested_model(),
                )
                .await;
            assert_eq!(reopened.status(), StatusCode::OK, "{runtime_name}");
            axum::body::to_bytes(reopened.into_body(), usize::MAX)
                .await
                .expect("reopened direct response should be readable");
            assert_eq!(upstream.requests().await.len(), 2, "{runtime_name}");

            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        });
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
            record.logical_model_public_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(
            record.logical_model_version_no,
            Some(created.logical_model.revision + 1)
        );
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(
            RequestRecordRepository::evidence_schema_version_for_test(
                &router.app_state.database(),
                &record.request_id,
            )
            .await
            .expect("Evidence receipt should exist"),
            15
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
fn r53_logical_suffix_execution_freezes_public_and_physical_evidence() {
    let fixture = openai_fixture();
    run_case("r53-logical-suffix-evidence", move |context| async move {
        let upstream =
            TestUpstream::spawn_json(StatusCode::OK, fixture.non_stream.upstream_response.clone())
                .await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .admin()
            .request_patch
            .create_variant(
                router.provider_id,
                None,
                suffix_patch_input(router.provider_id, None, "fast", true, "/temperature"),
            )
            .await
            .expect("Logical suffix should create");
        let logical = create_logical_model(&router, LOGICAL_ALIAS, true).await;
        let derived_name = format!("{LOGICAL_ALIAS}-fast");

        let response = router
            .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let request_id = assert_downstream_request_identity(&response);
        let response_body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("Logical suffix response should read");
        let response_body: Value = serde_json::from_slice(&response_body).unwrap();
        assert_eq!(response_body["model"], derived_name);

        let captured = upstream.requests().await;
        assert_eq!(
            captured.len(),
            1,
            "Logical suffix must dispatch exactly once"
        );
        let upstream_body: Value = serde_json::from_slice(&captured[0].body).unwrap();
        assert_eq!(upstream_body["model"], UPSTREAM_MODEL);
        assert_eq!(upstream_body["temperature"], json!(0.125));

        let record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(record.request_id, request_id);
        assert_eq!(
            record.requested_model_name.as_deref(),
            Some(derived_name.as_str())
        );
        assert_eq!(
            record.base_requested_model_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(record.resolved_patch_suffix.as_deref(), Some("fast"));
        assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(
            record.logical_model_public_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(
            record.logical_model_version_no,
            Some(logical.logical_model.revision + 1)
        );
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.provider_id, Some(router.provider_id));
        assert_eq!(
            RequestRecordRepository::evidence_schema_version_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap(),
            15
        );

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn r53_logical_suffix_channel_planning_failures_stop_before_upstream() {
    let missing_fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-missing-selected-evaluator",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                missing_fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &missing_fixture, &upstream.base_url).await;
            create_registry_only_suffix_contract(&router, "remote").await;
            let logical = create_logical_model(&router, "public-missing", true).await;
            router
                .app_state
                .secret_encryption()
                .reset_decrypt_call_count();

            let response = router
                .send_requested_model(
                    &missing_fixture,
                    false,
                    &missing_fixture.request.downstream,
                    "public-missing-remote",
                )
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(upstream.requests().await.is_empty());
            assert_eq!(router.app_state.secret_encryption().decrypt_call_count(), 0);
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap();
            assert_eq!(
                record.requested_model_name.as_deref(),
                Some("public-missing-remote")
            );
            assert_eq!(
                record.base_requested_model_name.as_deref(),
                Some("public-missing")
            );
            assert_eq!(record.resolved_patch_suffix.as_deref(), Some("remote"));
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, Some(router.model_id));
            assert_eq!(record.provider_id, Some(router.provider_id));
            assert_eq!(record.terminal_stage, ExecutionStage::Patch);
            assert_eq!(
                RequestRecordRepository::evidence_schema_version_for_test(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .unwrap(),
                15
            );
            upstream.shutdown().await;
        },
    );

    let tombstone_fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-selected-tombstone",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                tombstone_fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &tombstone_fixture, &upstream.base_url).await;
            create_registry_only_suffix_contract(&router, "masked").await;
            let source_variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_patch_input(router.provider_id, None, "masked", true, "/temperature"),
                )
                .await
                .unwrap();
            let model_tombstone = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    Some(router.model_id),
                    suffix_patch_input(
                        router.provider_id,
                        Some(router.model_id),
                        "masked",
                        false,
                        "/temperature",
                    ),
                )
                .await
                .unwrap();
            let logical = create_logical_model(&router, "public-masked", true).await;

            let response = router
                .send_requested_model(
                    &tombstone_fixture,
                    false,
                    &tombstone_fixture.request.downstream,
                    "public-masked-masked",
                )
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(upstream.requests().await.is_empty());
            let record = router.wait_for_record(RequestRecordStatus::Error).await;
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.provider_id, Some(router.provider_id));
            assert_eq!(record.resolved_patch_suffix.as_deref(), Some("masked"));
            assert_eq!(record.terminal_stage, ExecutionStage::Patch);
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap();
            assert_eq!(diagnostics.patch_evaluations.len(), 1);
            assert!(!diagnostics.patch_evaluations[0].executable);
            assert_eq!(
                diagnostics.patch_evaluations[0].failure_kind.as_deref(),
                Some("INVALID_CONFIGURATION")
            );
            assert_eq!(diagnostics.patch_layers.len(), 2);
            assert!(diagnostics.patch_layers.iter().any(|layer| {
                layer.variant_id == source_variant.variant.id
                    && layer.origin == "PROVIDER_SUFFIX"
                    && layer.status == "MASKED"
            }));
            assert!(diagnostics.patch_layers.iter().any(|layer| {
                layer.variant_id == model_tombstone.variant.id
                    && layer.origin == "MODEL_SUFFIX"
                    && layer.status == "MASKED"
                    && layer.tombstone
            }));
            assert_eq!(
                RequestRecordRepository::evidence_schema_version_for_test(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .unwrap(),
                15
            );
            upstream.shutdown().await;
        },
    );

    let conflict_fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-selected-conflict",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                conflict_fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &conflict_fixture, &upstream.base_url).await;
            let source_variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_patch_input(router.provider_id, None, "conflict", true, "/options"),
                )
                .await
                .unwrap();
            let model_variant = router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    Some(router.model_id),
                    suffix_patch_input(
                        router.provider_id,
                        Some(router.model_id),
                        "conflict",
                        true,
                        "/safe",
                    ),
                )
                .await
                .unwrap();
            let logical = create_logical_model(&router, "public-conflict", true).await;
            RequestPatchVariantRepository::replace_rule_target_for_test(
                &router.app_state.database(),
                model_variant.variant.id,
                i64::from(model_variant.rules[0].ordinal),
                "/options/temperature".to_string(),
            )
            .await
            .unwrap();
            router
                .app_state
                .catalog()
                .invalidate_models_catalog()
                .await
                .unwrap();

            let response = router
                .send_requested_model(
                    &conflict_fixture,
                    false,
                    &conflict_fixture.request.downstream,
                    "public-conflict-conflict",
                )
                .await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let request_id = assert_downstream_request_identity(&response);
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(upstream.requests().await.is_empty());
            router.app_state.flush_request_records().await;
            let record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap();
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.provider_id, Some(router.provider_id));
            assert_eq!(record.resolved_patch_suffix.as_deref(), Some("conflict"));
            assert_eq!(record.terminal_stage, ExecutionStage::Patch);
            let diagnostics = RequestRecordRepository::get_diagnostic_rows_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap();
            assert_eq!(diagnostics.patch_evaluations.len(), 1);
            assert!(!diagnostics.patch_evaluations[0].executable);
            assert_eq!(diagnostics.patch_evaluations[0].conflict_count, 1);
            assert_eq!(
                diagnostics.patch_evaluations[0].failure_kind.as_deref(),
                Some("CONFLICT")
            );
            assert_eq!(diagnostics.patch_conflicts.len(), 1);
            assert_eq!(
                diagnostics.patch_conflicts[0].lower_variant_id,
                source_variant.variant.id
            );
            assert_eq!(
                diagnostics.patch_conflicts[0].higher_variant_id,
                model_variant.variant.id
            );
            assert_eq!(
                RequestRecordRepository::evidence_schema_version_for_test(
                    &router.app_state.database(),
                    &request_id,
                )
                .await
                .unwrap(),
                15
            );
            upstream.shutdown().await;
        },
    );
}

#[test]
fn r53_logical_suffix_utility_is_rejected_as_a_capability_before_upstream() {
    let fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-utility-reject",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
            router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_patch_input(router.provider_id, None, "fast", true, "/temperature"),
                )
                .await
                .unwrap();
            let logical = create_logical_model(&router, LOGICAL_ALIAS, true).await;

            let response = router
                .send_raw_post(
                    "/openai/v1/embeddings".to_string(),
                    json!({"model": "public-chat-fast", "input": "hello"}),
                    DownstreamAuth::Bearer,
                )
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            let _request_id = canonical_request_id(&response);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                downstream_error_code(&body, DownstreamProtocol::Openai),
                Some("unsupported_capability_error")
            );
            assert!(upstream.requests().await.is_empty());
            let record = router
                .wait_for_record_without_source(RequestRecordStatus::Error)
                .await;
            assert_eq!(
                record.requested_model_name.as_deref(),
                Some("public-chat-fast")
            );
            assert_eq!(
                record.base_requested_model_name.as_deref(),
                Some("public-chat-fast")
            );
            assert_eq!(record.resolved_patch_suffix, None);
            assert_eq!(record.logical_model_id, Some(logical.logical_model.id));
            assert_eq!(record.model_id, None);
            assert_eq!(record.provider_id, None);
            assert_eq!(record.terminal_stage, ExecutionStage::Capability);
            upstream.shutdown().await;
        },
    );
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
        set_direct_access(&router, false).await;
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
            RequestRecordRepository::evidence_schema_version_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap(),
            15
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
        set_direct_access(&router, false).await;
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
            RequestRecordRepository::evidence_schema_version_for_test(
                &router.app_state.database(),
                &request_id,
            )
            .await
            .unwrap(),
            15
        );
        assert_initial_cost_evidence(
            &router.app_state,
            &record,
            RatingStatus::NotBillable,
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
fn lifecycle_switch_freezes_inflight_target_and_deletion_preserves_historical_facts() {
    let fixture = openai_fixture();
    run_case("r52-lifecycle-proxy-history", move |context| async move {
        let (upstream, reply_gate) = TestUpstream::spawn_gated_json(
            StatusCode::OK,
            fixture.non_stream.upstream_response.clone(),
        )
        .await;
        let router = Arc::new(RouterFixture::new(context, &fixture, &upstream.base_url).await);
        let second_target = router
            .app_state
            .admin()
            .model
            .create_model(CreateModelInput {
                provider_id: router.provider_id,
                public_name: "r52-second-target".to_string(),
                upstream_model_name: Some("r52-second-upstream".to_string()),
                model_kind: ModelKind::Chat,
                billing_mode: cyder_domain::enums::BillingMode::Free,
                is_enabled: true,
            })
            .await
            .expect("second lifecycle target should create through Admin");
        let logical = create_logical_model(&router, "public-lifecycle-history", true).await;
        let credit_before = configure_metered_ready_router(&router).await;

        let in_flight_router = Arc::clone(&router);
        let in_flight_fixture = fixture.clone();
        let in_flight = tokio::spawn(async move {
            let response = in_flight_router
                .send_requested_model(
                    &in_flight_fixture,
                    false,
                    &in_flight_fixture.request.downstream,
                    "public-lifecycle-history",
                )
                .await;
            let request_id = canonical_request_id(&response);
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("in-flight Logical response should read");
            (status, request_id, body)
        });
        reply_gate.wait_arrived().await;
        let captured_before_switch = upstream.requests().await;
        assert_eq!(captured_before_switch.len(), 1);
        let old_upstream_body: Value =
            serde_json::from_slice(&captured_before_switch[0].body).unwrap();
        assert_eq!(old_upstream_body["model"], UPSTREAM_MODEL);

        let switch_preview = router
            .app_state
            .admin()
            .lifecycle
            .preview_target_switch(logical.logical_model.id, second_target.id, 0)
            .await
            .expect("target switch should preview while the old plan is in flight");
        let switched = router
            .app_state
            .admin()
            .lifecycle
            .apply_target_switch(
                logical.logical_model.id,
                second_target.id,
                0,
                switch_preview.projection.contract_version(),
                switch_preview.state_fingerprint,
            )
            .await
            .expect("target switch should commit");
        assert!(switched.changed);
        assert_eq!(
            switched.logical_model.as_ref().map(|value| value.revision),
            Some(1)
        );

        reply_gate.release();
        let (old_status, old_request_id, old_body) = in_flight.await.unwrap();
        assert_eq!(old_status, StatusCode::OK);
        let old_body: Value = serde_json::from_slice(&old_body).unwrap();
        assert_logical_finite_public_identity(
            DownstreamProtocol::Openai,
            &old_body,
            "public-lifecycle-history",
            "in-flight old target",
        );
        let old_record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(old_record.request_id, old_request_id);
        assert_eq!(old_record.model_id, Some(router.model_id));
        assert_eq!(old_record.logical_model_id, Some(logical.logical_model.id));
        assert_eq!(old_record.logical_model_version_no, Some(1));
        wait_for_artifact_success(&router.app_state, 4).await;
        router.wait_for_api_key_lease_release().await;

        let new_response = router
            .send_requested_model(
                &fixture,
                false,
                &fixture.request.downstream,
                "public-lifecycle-history",
            )
            .await;
        assert_eq!(new_response.status(), StatusCode::OK);
        let new_request_id = canonical_request_id(&new_response);
        axum::body::to_bytes(new_response.into_body(), usize::MAX)
            .await
            .expect("post-switch Logical response should read");
        let new_record = router.wait_for_record(RequestRecordStatus::Success).await;
        assert_eq!(new_record.request_id, new_request_id);
        assert_eq!(new_record.model_id, Some(second_target.id));
        assert_eq!(new_record.logical_model_version_no, Some(2));
        let captured_after_switch = upstream.requests().await;
        assert_eq!(captured_after_switch.len(), 2);
        let new_upstream_body: Value =
            serde_json::from_slice(&captured_after_switch[1].body).unwrap();
        assert_eq!(new_upstream_body["model"], "r52-second-upstream");
        router.wait_for_api_key_lease_release().await;

        let delete_preview = router
            .app_state
            .admin()
            .lifecycle
            .preview_delete_logical_model(logical.logical_model.id)
            .await
            .expect("Logical deletion should preview");
        let deleted = router
            .app_state
            .admin()
            .lifecycle
            .apply_delete_logical_model(
                logical.logical_model.id,
                delete_preview.projection.contract_version(),
                delete_preview.state_fingerprint,
            )
            .await
            .expect("Logical deletion should commit");
        assert!(deleted.changed);

        let unavailable = router
            .send_requested_model(
                &fixture,
                false,
                &fixture.request.downstream,
                "public-lifecycle-history",
            )
            .await;
        assert_eq!(unavailable.status(), StatusCode::BAD_REQUEST);
        axum::body::to_bytes(unavailable.into_body(), usize::MAX)
            .await
            .expect("deleted Logical response should read");
        assert_eq!(
            upstream.requests().await.len(),
            2,
            "deleted Logical must fail before a third upstream call"
        );

        let historical_record = RequestRecordRepository::get_by_request_id(
            &router.app_state.database(),
            &old_request_id,
        )
        .await
        .expect("historical RequestRecord must survive Logical deletion");
        assert_eq!(historical_record.model_id, Some(router.model_id));
        assert_eq!(
            historical_record.logical_model_id,
            Some(logical.logical_model.id)
        );
        assert_eq!(historical_record.logical_model_version_no, Some(1));
        assert!(
            cyder_database::usage_fact::UsageFactRepository::load_for_request_record(
                &router.app_state.database(),
                historical_record.internal_record_id(),
            )
            .await
            .unwrap()
            .is_some(),
            "historical UsageFact must survive"
        );
        assert!(
            CostFactRepository::load(
                &router.app_state.database(),
                historical_record.internal_record_id(),
            )
            .await
            .unwrap()
            .is_some(),
            "historical CostFact must survive"
        );
        assert!(
            CreditAccountRepository::load_settlement_by_request(
                &router.app_state.database(),
                historical_record.internal_record_id(),
            )
            .await
            .unwrap()
            .is_some(),
            "historical Credit settlement must survive"
        );
        assert!(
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
            .any(|transaction| {
                transaction.kind == cyder_domain::enums::CreditTransactionKind::CostDebit
            }),
            "historical Credit debit must survive"
        );
        assert_eq!(
            RequestRecordRepository::evidence_schema_version_for_test(
                &router.app_state.database(),
                &old_request_id,
            )
            .await
            .unwrap(),
            15,
            "immutable Evidence V15 receipt must survive"
        );
        assert!(
            !read_artifact_identity(
                &router.app_state,
                &old_request_id,
                ArtifactKindV4::UpstreamResponse,
            )
            .await
            .is_empty(),
            "historical Artifact bytes must survive"
        );

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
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
            set_model_execution_flags(&router, Some(false), None).await;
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
        create_logical_model(&router, "public-invalid-source", true).await;
        router
            .corrupt_channel_base_url_for_test("http://user:secret@127.0.0.1:1/v1")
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
        assert_eq!(record.logical_model_id, None);
        assert_eq!(record.model_id, None);
        assert_eq!(record.terminal_stage, ExecutionStage::Capability);
        assert_eq!(record.error_code.as_deref(), Some("server_error"));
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
        let logical_model_id = router.app_state.database().id_generator().generate_id();
        let logical_version_id = router.app_state.database().id_generator().generate_id();
        let fence = router
            .app_state
            .catalog()
            .begin_models_catalog_mutation()
            .await;
        database
            .execute_unbounded_fixture_batch(format!(
                "BEGIN;
                 INSERT INTO logical_model (
                     id, current_version_id, current_public_name, model_kind, description,
                     revision, deleted_at, created_at, updated_at
                 ) VALUES (
                     {logical_model_id}, {logical_version_id}, 'public-invariant', 'EMBEDDING',
                     'invalid test fixture', 0, NULL, 1, 1
                 );
                 INSERT INTO logical_model_version (
                     id, logical_model_id, version_no, public_name, target_model_id,
                     is_enabled, created_at
                 ) VALUES (
                     {logical_version_id}, {logical_model_id}, 1, 'public-invariant', {}, TRUE, 1
                 );
                 COMMIT;",
                router.model_id
            ))
            .await;
        assert!(
            router
                .app_state
                .catalog()
                .finish_models_catalog_mutation_committed(
                    fence,
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "logical_model",
                        logical_model_id,
                        Some(0),
                    ),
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
                "UPDATE logical_model
                 SET deleted_at = 2, revision = 1, updated_at = 2
                 WHERE id = {logical_model_id};"
            ))
            .await;
        assert!(
            router
                .app_state
                .catalog()
                .get_logical_model_by_name("public-invariant")
                .await
                .unwrap()
                .is_none()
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
                .begin_models_catalog_mutation()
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
                .finish_models_catalog_mutation_noop(fence)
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
            record.logical_model_public_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(
            record.logical_model_version_no,
            Some(created.logical_model.revision + 1)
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
            record.logical_model_public_name.as_deref(),
            Some(LOGICAL_ALIAS)
        );
        assert_eq!(record.model_id, Some(router.model_id));
        assert_eq!(record.downstream_http_status, Some(499));

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn r53_logical_suffix_acl_is_independent_from_physical_acl_for_base_and_derived() {
    let fixture = openai_fixture();
    run_case(
        "r53-logical-suffix-acl-independent",
        move |context| async move {
            let upstream = TestUpstream::spawn_json(
                StatusCode::OK,
                fixture.non_stream.upstream_response.clone(),
            )
            .await;
            let router = RouterFixture::new_with_default_action(
                context,
                &fixture,
                &upstream.base_url,
                Action::Deny,
            )
            .await;
            router
                .app_state
                .admin()
                .request_patch
                .create_variant(
                    router.provider_id,
                    None,
                    suffix_patch_input(router.provider_id, None, "fast", true, "/temperature"),
                )
                .await
                .expect("Logical ACL suffix should create");
            let created = create_logical_model(&router, LOGICAL_ALIAS, true).await;
            let derived_name = format!("{LOGICAL_ALIAS}-fast");

            replace_acl(
                &router,
                vec![acl_rule(
                    Action::Allow,
                    RuleScope::Model,
                    None,
                    Some(router.model_id),
                    None,
                    1,
                )],
            )
            .await;
            let denied = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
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
            assert_eq!(
                denied_record.requested_model_name.as_deref(),
                Some(derived_name.as_str())
            );
            assert_eq!(
                denied_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(denied_record.resolved_patch_suffix.as_deref(), Some("fast"));
            assert_eq!(denied_record.model_id, None);
            assert!(upstream.requests().await.is_empty());

            let denied_base = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
                .await;
            assert_eq!(denied_base.status(), StatusCode::FORBIDDEN);
            let denied_base_id = canonical_request_id(&denied_base);
            axum::body::to_bytes(denied_base.into_body(), usize::MAX)
                .await
                .unwrap();
            router.app_state.flush_request_records().await;
            let denied_base_record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &denied_base_id,
            )
            .await
            .unwrap();
            assert_eq!(
                denied_base_record.requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(
                denied_base_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(denied_base_record.resolved_patch_suffix, None);
            assert_eq!(
                denied_base_record.logical_model_id,
                Some(created.logical_model.id)
            );
            assert_eq!(denied_base_record.model_id, None);
            assert_eq!(
                denied_base_record.terminal_stage,
                ExecutionStage::Governance
            );
            assert!(upstream.requests().await.is_empty());

            replace_acl(
                &router,
                vec![
                    acl_rule(
                        Action::Deny,
                        RuleScope::Model,
                        None,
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
                .send_requested_model(&fixture, false, &fixture.request.downstream, &derived_name)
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
            assert_eq!(
                allowed_record.requested_model_name.as_deref(),
                Some(derived_name.as_str())
            );
            assert_eq!(
                allowed_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(
                allowed_record.resolved_patch_suffix.as_deref(),
                Some("fast")
            );
            assert_eq!(allowed_record.model_id, Some(router.model_id));
            assert_eq!(upstream.requests().await.len(), 1);

            router.wait_for_api_key_lease_release().await;

            let allowed_base = router
                .send_requested_model(&fixture, false, &fixture.request.downstream, LOGICAL_ALIAS)
                .await;
            assert_eq!(allowed_base.status(), StatusCode::OK);
            let allowed_base_id = canonical_request_id(&allowed_base);
            axum::body::to_bytes(allowed_base.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(upstream.requests().await.len(), 2);
            router.app_state.flush_request_records().await;
            let allowed_base_record = RequestRecordRepository::get_by_request_id(
                &router.app_state.database(),
                &allowed_base_id,
            )
            .await
            .unwrap();
            assert_eq!(
                allowed_base_record.requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(
                allowed_base_record.base_requested_model_name.as_deref(),
                Some(LOGICAL_ALIAS)
            );
            assert_eq!(allowed_base_record.resolved_patch_suffix, None);
            assert_eq!(
                allowed_base_record.logical_model_id,
                Some(created.logical_model.id)
            );
            assert_eq!(allowed_base_record.model_id, Some(router.model_id));
            assert_eq!(allowed_base_record.provider_id, Some(router.provider_id));

            router.wait_for_api_key_lease_release().await;
            upstream.shutdown().await;
        },
    );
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
            disabled_record.logical_model_public_name.as_deref(),
            Some("disabled-chat")
        );
        assert_eq!(disabled_record.model_id, None);
        assert!(upstream.requests().await.is_empty());

        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn r53_logical_suffix_models_list_surfaces_use_public_shapes_without_upstream_dispatch() {
    let fixture = openai_fixture();
    run_case("logical-models-list-shapes", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        router
            .app_state
            .admin()
            .request_patch
            .create_variant(
                router.provider_id,
                None,
                suffix_patch_input(router.provider_id, None, "fast", true, "/temperature"),
            )
            .await
            .expect("Logical directory suffix should create");
        create_logical_model(&router, LOGICAL_ALIAS, true).await;
        let derived_alias = format!("{LOGICAL_ALIAS}-fast");
        let direct_name = router.requested_model();
        set_direct_access(&router, false).await;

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
                let models = body["models"].as_array().unwrap();
                assert!(
                    models.contains(&json!({"name": format!("models/{LOGICAL_ALIAS}")})),
                    "{path}"
                );
                assert!(
                    models.contains(&json!({"name": format!("models/{derived_alias}")})),
                    "{path}"
                );
                assert!(
                    models
                        .iter()
                        .all(|item| item["name"] != format!("models/{direct_name}")),
                    "{path}: direct-disabled physical name must be absent"
                );
            } else {
                let models = body["data"].as_array().unwrap();
                let logical = models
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
                assert_eq!(
                    models
                        .iter()
                        .filter(|item| item["id"] == derived_alias)
                        .count(),
                    1,
                    "{path}: derived Logical name should be unique"
                );
                assert_eq!(
                    models
                        .iter()
                        .find(|item| item["id"] == derived_alias)
                        .unwrap(),
                    &json!({
                        "id": derived_alias,
                        "object": "model",
                        "owned_by": "cyder"
                    }),
                    "{path}"
                );
                assert!(
                    models.iter().all(|item| item["id"] != direct_name),
                    "{path}: direct-disabled physical name must be absent"
                );
            }
        }

        assert!(upstream.requests().await.is_empty());
        router.wait_for_api_key_lease_release().await;
        upstream.shutdown().await;
    });
}

#[test]
fn models_list_fails_closed_while_models_catalog_is_mutating() {
    let fixture = openai_fixture();
    run_case("logical-models-list-fence", move |context| async move {
        let upstream = TestUpstream::spawn_json(StatusCode::OK, json!({"unexpected": true})).await;
        let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
        create_logical_model(&router, LOGICAL_ALIAS, true).await;

        let fence = router
            .app_state
            .catalog()
            .begin_models_catalog_mutation()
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
            .finish_models_catalog_mutation_noop(fence)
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
