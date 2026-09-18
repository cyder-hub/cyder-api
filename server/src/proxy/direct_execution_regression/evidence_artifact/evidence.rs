use super::*;

#[test]
fn responses_target_fixtures_define_four_complete_protocols_and_native_evidence() {
    let target = responses_target_golden();
    let fixtures = responses_target_fixtures();

    assert_eq!(target.base_url, "/v1");
    assert_eq!(target.channel_type, ChannelType::ResponsesCompatible);
    assert_eq!(target.upstream_path, "/v1/responses");
    assert_eq!(
        fixtures.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        vec!["openai", "responses", "anthropic", "gemini"]
    );
    assert_eq!(target.requests.len(), 4);

    for (name, fixture) in fixtures {
        validate_fixture(name, &fixture);
        assert_eq!(
            fixture.channel_type,
            ChannelType::ResponsesCompatible,
            "{name}"
        );
        assert_eq!(fixture.request.upstream_path, "/v1/responses", "{name}");
        assert_eq!(fixture.stream.upstream_path, "/v1/responses", "{name}");
        assert_eq!(
            fixture.cancellation.upstream_path, "/v1/responses",
            "{name}"
        );
        assert_eq!(
            fixture
                .upstream_headers
                .get("authorization")
                .map(String::as_str),
            Some("Bearer provider-baseline-secret"),
            "{name}"
        );
        for request in [&fixture.request.upstream, &fixture.stream.upstream_request] {
            assert_eq!(request["model"], "$UPSTREAM_MODEL", "{name}");
            assert_eq!(request["store"], false, "{name}");
        }
        if name == "responses" {
            assert!(fixture.request.upstream.get("stream").is_none(), "{name}");
        } else {
            assert_eq!(fixture.request.upstream["stream"], false, "{name}");
        }
        assert_eq!(fixture.stream.upstream_request["stream"], true, "{name}");
        assert_eq!(
            fixture.non_stream.upstream_response["status"], "completed",
            "{name}"
        );
        assert_eq!(
            fixture.non_stream.upstream_response["usage"]["input_tokens"], 11,
            "{name}"
        );
        assert_eq!(
            fixture.non_stream.upstream_response["usage"]["output_tokens"], 7,
            "{name}"
        );
    }

    assert_eq!(
        (target.usage.input, target.usage.output, target.usage.total),
        (11, 7, 18)
    );
    assert!(
        target
            .stream_events
            .iter()
            .any(|event| event.data["type"] == "response.output_text.done")
    );
    assert!(
        target
            .stream_events
            .iter()
            .any(|event| event.data["type"] == "response.completed")
    );
    assert_eq!(target.error.http_429.status, 429);
    assert_eq!(target.error.failed_response["status"], "failed");
    assert_eq!(target.error.error_event.event.as_deref(), Some("error"));
    assert_eq!(target.error.error_event.data["type"], "error");
    assert_eq!(
        target.cancellation.first_upstream_event.data["response"]["status"],
        "in_progress"
    );
}

#[test]
fn r3_19_gemini_advanced_evidence_registry_has_16_unique_cells_and_4_full_12_loss() {
    const EVIDENCE: [(&str, &str, &str, &str); 16] = [
        (
            "openai",
            "tools",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::openai_to_gemini_tools_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "tools",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::responses_to_gemini_tools_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "tools",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::anthropic_to_gemini_tools_cell_has_typed_controlled_loss",
        ),
        (
            "gemini",
            "tools",
            "full",
            "crate::proxy::direct_execution_regression::gemini_to_gemini_tools_cell_is_full",
        ),
        (
            "openai",
            "reasoning",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::openai_to_gemini_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "reasoning",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::responses_to_gemini_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "reasoning",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::anthropic_to_gemini_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "gemini",
            "reasoning",
            "full",
            "crate::proxy::direct_execution_regression::gemini_to_gemini_reasoning_cell_is_full",
        ),
        (
            "openai",
            "multimodal",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::openai_to_gemini_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "multimodal",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::responses_to_gemini_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "multimodal",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::anthropic_to_gemini_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "gemini",
            "multimodal",
            "full",
            "crate::proxy::direct_execution_regression::gemini_to_gemini_multimodal_cell_is_full",
        ),
        (
            "openai",
            "structured_output",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::openai_to_gemini_structured_output_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "structured_output",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::responses_to_gemini_structured_output_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "structured_output",
            "controlled_loss",
            "crate::proxy::direct_execution_regression::anthropic_to_gemini_structured_output_cell_has_typed_controlled_loss",
        ),
        (
            "gemini",
            "structured_output",
            "full",
            "crate::proxy::direct_execution_regression::gemini_to_gemini_structured_output_cell_is_full",
        ),
    ];

    let mut cells = BTreeSet::new();
    let mut references = BTreeSet::new();
    let mut full = 0;
    let mut controlled_loss = 0;
    for (downstream, capability, status, reference) in EVIDENCE {
        assert!(cells.insert((downstream, capability)));
        assert!(references.insert(reference));
        assert!(reference.starts_with("crate::proxy::direct_execution_regression::"));
        match status {
            "full" => {
                assert_eq!(downstream, "gemini");
                full += 1;
            }
            "controlled_loss" => {
                assert_ne!(downstream, "gemini");
                controlled_loss += 1;
            }
            unexpected => panic!("unexpected Gemini advanced status: {unexpected}"),
        }
    }
    assert_eq!(cells.len(), 16);
    assert_eq!(references.len(), 16);
    assert_eq!((full, controlled_loss), (4, 12));
}

#[test]
fn r3_19_gemini_target_evidence_registry_covers_exactly_24_base_dimensions() {
    const DIMENSIONS: [&str; 6] = [
        "non_stream_text",
        "stream_text",
        "usage",
        "normal_termination",
        "upstream_error",
        "cancellation",
    ];
    const EVIDENCE: [(&str, &str); 4] = [
        (
            "openai",
            "crate::proxy::direct_execution_regression::openai_to_gemini_base_cell_is_verified",
        ),
        (
            "responses",
            "crate::proxy::direct_execution_regression::responses_to_gemini_base_cell_is_verified",
        ),
        (
            "anthropic",
            "crate::proxy::direct_execution_regression::anthropic_to_gemini_base_cell_is_verified",
        ),
        (
            "gemini",
            "crate::proxy::direct_execution_regression::gemini_to_gemini_base_cell_is_verified",
        ),
    ];

    let mut cells = BTreeSet::new();
    let mut references = BTreeSet::new();
    for (downstream, reference) in EVIDENCE {
        assert!(reference.starts_with("crate::proxy::direct_execution_regression::"));
        assert!(references.insert(reference));
        for dimension in DIMENSIONS {
            assert!(cells.insert((downstream, dimension)));
        }
    }
    assert_eq!(cells.len(), 24);
    assert_eq!(references.len(), 4);
}

#[test]
fn r3_19_gemini_vertex_profile_evidence_registry_covers_all_four_operations() {
    const EVIDENCE: [(&str, &str); 5] = [
        (
            "generate_and_stream",
            "crate::proxy::direct_execution_regression::r3_19_gemini_and_vertex_profiles_execute_equivalent_generate_and_stream_contracts",
        ),
        (
            "count_tokens",
            "crate::proxy::direct_execution_regression::r3_19_count_tokens_two_legal_shapes_use_gemini_and_vertex_once_without_usage",
        ),
        (
            "source_check",
            "crate::controller::provider::tests::gemini_and_vertex_source_check_send_shared_minimal_contract_once",
        ),
        (
            "precredential_safety",
            "crate::proxy::direct_execution_regression::r3_19_gemini_and_vertex_unsafe_collection_query_is_precredential_zero_call",
        ),
        (
            "vertex_extensions",
            "crate::proxy::direct_execution_regression::r3_19_vertex_extended_safety_finish_and_usage_use_the_shared_gemini_observer",
        ),
    ];
    let registry = EVIDENCE.into_iter().collect::<BTreeMap<_, _>>();
    assert_eq!(registry.len(), EVIDENCE.len());
    assert_eq!(
        registry.keys().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "generate_and_stream",
            "count_tokens",
            "source_check",
            "precredential_safety",
            "vertex_extensions",
        ])
    );
    assert!(
        registry
            .values()
            .all(|reference| reference.contains("::") && !reference.contains("cyder_transform::"))
    );
}

#[test]
fn anthropic_target_evidence_registry_covers_24_base_dimensions_and_16_advanced_cells() {
    const BASE_DIMENSIONS: [&str; 6] = [
        "non_stream_text",
        "stream_text",
        "usage",
        "normal_termination",
        "upstream_error",
        "cancellation",
    ];
    const DOWNSTREAMS: [&str; 4] = ["openai", "responses", "anthropic", "gemini"];
    const BASE_EVIDENCE: [(&str, &str); 9] = [
        (
            "r3-18-openai-base",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_base_cell_success_is_verified",
        ),
        (
            "r3-18-responses-base",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_base_cell_success_is_verified",
        ),
        (
            "r3-18-anthropic-base",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_base_cell_success_is_verified",
        ),
        (
            "r3-18-gemini-base",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_base_cell_success_is_verified",
        ),
        (
            "r3-18-openai-upstream-error",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_base_request_is_verified",
        ),
        (
            "r3-18-responses-upstream-error",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_base_request_is_verified",
        ),
        (
            "r3-18-anthropic-upstream-error",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_base_request_is_verified",
        ),
        (
            "r3-18-gemini-upstream-error",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_base_request_is_verified",
        ),
        (
            "r3-18-cancellation",
            "crate::proxy::direct_execution_regression::anthropic_target_precommit_client_cancellation_returns_499_and_releases_once",
        ),
    ];
    const ADVANCED_EVIDENCE: [(&str, &str, &str, &str, &str); 16] = [
        (
            "openai",
            "tools",
            "full",
            "r3-18-openai-tools-cell",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_tools_cell_is_full",
        ),
        (
            "responses",
            "tools",
            "full",
            "r3-18-responses-tools-cell",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_tools_cell_is_full",
        ),
        (
            "anthropic",
            "tools",
            "full",
            "r3-18-anthropic-tools-cell",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_tools_cell_is_full",
        ),
        (
            "gemini",
            "tools",
            "controlled_loss",
            "r3-18-gemini-tools-cell",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_tools_cell_has_typed_controlled_loss",
        ),
        (
            "openai",
            "reasoning",
            "controlled_loss",
            "r3-18-openai-reasoning-cell",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "reasoning",
            "controlled_loss",
            "r3-18-responses-reasoning-cell",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "reasoning",
            "full",
            "r3-18-anthropic-reasoning-cell",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_reasoning_cell_is_full",
        ),
        (
            "gemini",
            "reasoning",
            "controlled_loss",
            "r3-18-gemini-reasoning-cell",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_reasoning_cell_has_typed_controlled_loss",
        ),
        (
            "openai",
            "multimodal",
            "controlled_loss",
            "r3-18-openai-multimodal-cell",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "multimodal",
            "controlled_loss",
            "r3-18-responses-multimodal-cell",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "multimodal",
            "full",
            "r3-18-anthropic-multimodal-cell",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_multimodal_cell_is_full",
        ),
        (
            "gemini",
            "multimodal",
            "controlled_loss",
            "r3-18-gemini-multimodal-cell",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_multimodal_cell_has_typed_controlled_loss",
        ),
        (
            "openai",
            "structured_output",
            "controlled_loss",
            "r3-18-openai-structured-cell",
            "crate::proxy::direct_execution_regression::openai_to_anthropic_structured_output_cell_has_typed_controlled_loss",
        ),
        (
            "responses",
            "structured_output",
            "controlled_loss",
            "r3-18-responses-structured-cell",
            "crate::proxy::direct_execution_regression::responses_to_anthropic_structured_output_cell_has_typed_controlled_loss",
        ),
        (
            "anthropic",
            "structured_output",
            "full",
            "r3-18-anthropic-structured-cell",
            "crate::proxy::direct_execution_regression::anthropic_to_anthropic_structured_output_cell_is_full",
        ),
        (
            "gemini",
            "structured_output",
            "controlled_loss",
            "r3-18-gemini-structured-cell",
            "crate::proxy::direct_execution_regression::gemini_to_anthropic_structured_output_cell_has_typed_controlled_loss",
        ),
    ];

    let base_catalog = BASE_EVIDENCE.into_iter().collect::<BTreeMap<_, _>>();
    assert_eq!(base_catalog.len(), BASE_EVIDENCE.len());
    assert!(
        base_catalog
            .values()
            .all(|reference| reference.starts_with("crate::proxy::direct_execution_regression::"))
    );

    let mut base_cells = BTreeSet::new();
    let mut used_base_evidence = BTreeSet::new();
    for downstream in DOWNSTREAMS {
        let success = format!("r3-18-{downstream}-base");
        let upstream_error = format!("r3-18-{downstream}-upstream-error");
        for (dimension, evidence_id) in [
            ("non_stream_text", success.as_str()),
            ("stream_text", success.as_str()),
            ("usage", success.as_str()),
            ("normal_termination", success.as_str()),
            ("upstream_error", upstream_error.as_str()),
            ("cancellation", "r3-18-cancellation"),
        ] {
            assert!(BASE_DIMENSIONS.contains(&dimension));
            assert!(base_catalog.contains_key(evidence_id));
            assert!(base_cells.insert((downstream, dimension)));
            used_base_evidence.insert(evidence_id.to_string());
        }
    }
    assert_eq!(base_cells.len(), DOWNSTREAMS.len() * BASE_DIMENSIONS.len());
    assert_eq!(used_base_evidence.len(), BASE_EVIDENCE.len());

    let mut advanced_cells = BTreeSet::new();
    let mut advanced_ids = BTreeSet::new();
    let mut advanced_references = BTreeSet::new();
    let mut full = 0;
    let mut controlled_loss = 0;
    for (downstream, capability, status, evidence_id, reference) in ADVANCED_EVIDENCE {
        assert!(DOWNSTREAMS.contains(&downstream));
        assert!(["tools", "reasoning", "multimodal", "structured_output"].contains(&capability));
        assert!(advanced_cells.insert((downstream, capability)));
        assert!(advanced_ids.insert(evidence_id));
        assert!(advanced_references.insert(reference));
        assert!(reference.starts_with("crate::proxy::direct_execution_regression::"));
        match status {
            "full" => full += 1,
            "controlled_loss" => controlled_loss += 1,
            unexpected => panic!("unexpected Anthropic advanced status: {unexpected}"),
        }
    }
    assert_eq!(advanced_cells.len(), DOWNSTREAMS.len() * 4);
    assert_eq!((full, controlled_loss), (6, 10));
}
