fn parse_and_validate(source: &str) -> Result<CompatibilityMatrix, String> {
    let matrix = serde_yaml::from_str::<CompatibilityMatrix>(source)
        .map_err(|error| format!("parse {SOURCE_RELATIVE_PATH}: {error}"))?;
    validate_matrix(&matrix)?;
    Ok(matrix)
}

fn validate_matrix(matrix: &CompatibilityMatrix) -> Result<(), String> {
    if matrix.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "schema_version must be {SCHEMA_VERSION}, found {}",
            matrix.schema_version
        ));
    }
    if matrix.downstream_protocols != DownstreamProtocol::ALL {
        return Err(
            "downstream_protocols must declare the exact four runtime protocols".to_string(),
        );
    }
    if matrix.upstream_protocols != UpstreamProtocol::ALL {
        return Err("upstream_protocols must declare the exact four runtime protocols".to_string());
    }

    let evidence = validate_evidence(&matrix.evidence)?;
    validate_r316_executable_evidence(&evidence)?;
    validate_r317_executable_evidence(&evidence)?;
    validate_r318_executable_evidence(&evidence)?;
    validate_r319_executable_evidence(&evidence)?;
    validate_r44_executable_evidence(&evidence)?;
    validate_r45_executable_evidence(&evidence)?;
    validate_r46_executable_evidence(&evidence)?;
    validate_r47_executable_evidence(&evidence)?;
    validate_r48_executable_evidence(&evidence)?;
    validate_r49_executable_evidence(&evidence)?;
    validate_downstream_error_contracts(&matrix.downstream_error_contracts, &evidence)?;
    validate_transform_runtime_contract(&matrix.transform_runtime_contract, &evidence)?;
    validate_upstream_source_contract(&matrix.upstream_source_contract, &evidence)?;
    validate_upstream_source_profiles(&matrix.upstream_source_profiles)?;
    validate_openai_wire_profiles(&matrix.openai_wire_profiles, &evidence)?;
    validate_gemini_wire_contract(&matrix.gemini_wire_contract, &evidence)?;
    validate_usage_fact_contract(&matrix.usage_fact_contract, &evidence)?;
    validate_routes(&matrix.routes)?;
    validate_generation_cells(&matrix.generation_cells, &evidence)?;
    validate_generation_usage_cells(&matrix.generation_usage_cells, &evidence)?;
    validate_utilities(&matrix.utilities, &evidence)?;
    Ok(())
}

const REQUIRED_TRANSFORM_RUNTIME_EVIDENCE: [(&str, &str); 7] = [
    (
        "r3-15-transform-quality-contract",
        "transform::quality::tests::test_transform_contract_summary_covers_failures_outcomes_and_accounting",
    ),
    (
        "r3-15-transform-payload-free-contract",
        "transform::quality::tests::test_transform_contract_report_omits_payload_and_safe_summary",
    ),
    (
        "r3-15-same-wire-passthrough",
        "proxy::direct_execution_regression::same_wire_non_stream_observation_failure_preserves_upstream_bytes",
    ),
    (
        "r3-15-minor-loss-runtime",
        "proxy::direct_execution_regression::retained_cross_wire_minor_loss_succeeds_once_and_drops_only_audited_metadata",
    ),
    (
        "r3-15-four-protocol-stream-failure",
        "proxy::direct_execution_regression::four_public_protocols_emit_one_native_terminal_on_cross_wire_stream_decode_failure",
    ),
    (
        "r3-15-target-stream-failure",
        "proxy::direct_execution_regression::cross_wire_target_stream_rejection_emits_one_native_terminal_and_releases_resources",
    ),
    (
        "r4-4-non-stream-transform-runtime",
        "proxy::direct_execution_regression::cross_wire_non_stream_minor_loss_is_persisted_without_payload",
    ),
];

const REQUIRED_R316_EXECUTABLE_EVIDENCE: [(&str, &str); 27] = [
    (
        "r3-16-reasoning-direct",
        "proxy::direct_execution_regression::all_public_downstream_reasoning_controls_reach_the_openai_target",
    ),
    (
        "r3-16-reasoning-responses-diagnostic",
        "transform::facade::tests::responses_reasoning_effort_maps_to_openai_and_summary_is_safely_ignored",
    ),
    (
        "r3-16-reasoning-anthropic-diagnostic",
        "transform::facade::tests::anthropic_qualitative_reasoning_maps_to_openai_without_injecting_cot",
    ),
    (
        "r3-16-reasoning-gemini-diagnostic",
        "transform::facade::tests::gemini_reasoning_controls_map_to_openai_with_budget_sentinels",
    ),
    (
        "r3-16-reasoning-conflict-reject",
        "proxy::direct_execution_regression::registered_request_conflicts_are_rejected_before_credential_or_upstream_use",
    ),
    (
        "r3-16-reasoning-responses-reject",
        "proxy::direct_execution_regression::malformed_responses_reasoning_is_rejected_before_credential_or_upstream_use",
    ),
    (
        "r3-16-multimodal-direct",
        "proxy::direct_execution_regression::all_public_downstream_multimodal_inputs_reach_the_openai_target",
    ),
    (
        "r3-16-multimodal-responses-diagnostic",
        "transform::facade::tests::responses_multimodal_input_maps_to_openai_image_audio_and_file_parts",
    ),
    (
        "r3-16-multimodal-anthropic-diagnostic",
        "transform::facade::tests::anthropic_multimodal_input_maps_to_openai_without_textualizing_payloads",
    ),
    (
        "r3-16-multimodal-gemini-diagnostic",
        "transform::facade::tests::gemini_multimodal_input_classifies_inline_media_for_openai",
    ),
    (
        "r3-16-multimodal-reject",
        "proxy::direct_execution_regression::all_public_downstreams_reject_unportable_media_before_credentials",
    ),
    (
        "r3-16-structured-direct",
        "proxy::direct_execution_regression::all_public_downstream_structured_outputs_reach_the_openai_target",
    ),
    (
        "r3-16-structured-responses-transform",
        "transform::facade::tests::responses_structured_outputs_preserve_json_object_and_schema_contracts",
    ),
    (
        "r3-16-structured-anthropic-diagnostic",
        "transform::facade::tests::anthropic_structured_output_synthesizes_a_stable_openai_name",
    ),
    (
        "r3-16-structured-gemini-diagnostic",
        "transform::facade::tests::gemini_structured_output_preserves_constraints_and_drops_only_property_ordering",
    ),
    (
        "r3-16-structured-reject",
        "proxy::direct_execution_regression::all_public_downstreams_reject_unrepresentable_structured_outputs_before_credentials",
    ),
    (
        "r3-16-tools-direct",
        "proxy::direct_execution_regression::all_public_downstream_portable_tool_lifecycles_reach_the_openai_target",
    ),
    (
        "r3-16-tools-cross-wire-transform",
        "transform::facade::tests::portable_tool_controls_from_each_cross_wire_protocol_reach_openai",
    ),
    (
        "r3-16-tools-stable-results",
        "transform::facade::tests::missing_tool_call_ids_are_stable_and_structured_results_are_canonical_text",
    ),
    (
        "r3-16-tools-reject",
        "proxy::direct_execution_regression::forced_nonportable_cross_wire_tools_reject_before_credentials",
    ),
    (
        "r3-16-profile-field-policy",
        "transform::providers::openai::target::tests::profiles_apply_distinct_unknown_field_policies",
    ),
    (
        "r3-16-profile-source-contract",
        "database::migration_smoke_tests::sqlite_r316_destructive_upgrade_enforces_openai_upstream_contract",
    ),
    (
        "r3-16-gemini-openai-closed-policy",
        "proxy::direct_execution_regression::gemini_openai_profile_rejects_unknown_and_conflicting_chat_fields_before_credentials",
    ),
    (
        "r3-16-embeddings-direct",
        "proxy::direct_execution_regression::embeddings_execute_once_for_each_openai_wire_profile_and_preserve_the_response",
    ),
    (
        "r3-16-embeddings-reject",
        "proxy::direct_execution_regression::invalid_embeddings_requests_are_rejected_before_credentials_and_network",
    ),
    (
        "r3-16-rerank-direct",
        "proxy::direct_execution_regression::compatible_rerank_is_a_single_call_transparent_transport_without_private_usage_parsing",
    ),
    (
        "r3-16-rerank-profile-guard",
        "proxy::direct_execution_regression::rerank_requires_an_enabled_compatible_source_before_credential_decryption",
    ),
];

include!("evidence.rs");
include!("contracts.rs");
include!("generation.rs");
include!("utilities.rs");
