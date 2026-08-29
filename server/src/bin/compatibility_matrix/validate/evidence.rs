fn validate_r316_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R316_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R3.16 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R3.16 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R317_EXECUTABLE_EVIDENCE: [(&str, &str); 36] = [
    (
        "r3-17-fixture-scope",
        "proxy::direct_execution_regression::responses_target_fixtures_define_four_complete_protocols_and_native_evidence",
    ),
    (
        "r3-17-stateless-policy",
        "proxy::direct_execution_regression::responses_stateful_controls_are_rejected_before_credential_or_upstream_use",
    ),
    (
        "r3-17-materializer",
        "proxy::direct_execution_regression::responses_target_materializes_native_requests_for_all_public_downstreams_and_modes",
    ),
    (
        "r3-17-source-check",
        "controller::provider::tests::responses_source_check_saved_and_draft_keys_share_native_contract_without_request_records",
    ),
    (
        "r3-17-openai-base",
        "proxy::direct_execution_regression::openai_to_responses_base_cell_success_is_verified",
    ),
    (
        "r3-17-responses-base",
        "proxy::direct_execution_regression::responses_to_responses_base_cell_success_is_verified",
    ),
    (
        "r3-17-anthropic-base",
        "proxy::direct_execution_regression::anthropic_to_responses_base_cell_success_is_verified",
    ),
    (
        "r3-17-gemini-base",
        "proxy::direct_execution_regression::gemini_to_responses_base_cell_success_is_verified",
    ),
    (
        "r3-17-http-error",
        "proxy::direct_execution_regression::responses_target_http_429_is_authentic_bounded_and_never_retried_for_all_downstreams",
    ),
    (
        "r3-17-cancellation",
        "proxy::direct_execution_regression::responses_target_precommit_client_cancellation_returns_499_and_releases_once",
    ),
    (
        "r3-17-terminal-usage",
        "proxy::direct_execution_regression::responses_non_stream_incomplete_succeeds_but_failed_and_illegal_finals_are_not",
    ),
    (
        "r3-17-stream-terminal-error",
        "proxy::direct_execution_regression::responses_stream_failed_and_error_events_emit_one_terminal_for_all_downstreams",
    ),
    (
        "r3-17-stream-eof",
        "proxy::direct_execution_regression::responses_stream_eof_without_terminal_fails_closed_for_all_downstreams",
    ),
    (
        "r3-17-body-limit",
        "proxy::direct_execution_regression::responses_target_success_body_limits_fail_for_all_downstreams",
    ),
    (
        "r3-17-route-boundary",
        "proxy::direct_execution_regression::responses_stateful_resource_paths_are_unregistered_and_have_zero_side_effects",
    ),
    (
        "r3-17-models-boundary",
        "proxy::direct_execution_regression::models_routes_apply_static_kind_and_source_operation_filters_without_exposing_kind",
    ),
    (
        "r3-17-openai-tools-cell",
        "proxy::direct_execution_regression::openai_to_responses_tools_cell_is_full",
    ),
    (
        "r3-17-responses-tools-cell",
        "proxy::direct_execution_regression::responses_to_responses_tools_cell_is_full",
    ),
    (
        "r3-17-anthropic-tools-cell",
        "proxy::direct_execution_regression::anthropic_to_responses_tools_cell_is_full",
    ),
    (
        "r3-17-gemini-tools-cell",
        "proxy::direct_execution_regression::gemini_to_responses_tools_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-openai-reasoning-cell",
        "proxy::direct_execution_regression::openai_to_responses_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-responses-reasoning-cell",
        "proxy::direct_execution_regression::responses_to_responses_reasoning_cell_is_full",
    ),
    (
        "r3-17-anthropic-reasoning-cell",
        "proxy::direct_execution_regression::anthropic_to_responses_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-gemini-reasoning-cell",
        "proxy::direct_execution_regression::gemini_to_responses_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-openai-multimodal-cell",
        "proxy::direct_execution_regression::openai_to_responses_multimodal_cell_is_full",
    ),
    (
        "r3-17-responses-multimodal-cell",
        "proxy::direct_execution_regression::responses_to_responses_multimodal_cell_is_full",
    ),
    (
        "r3-17-anthropic-multimodal-cell",
        "proxy::direct_execution_regression::anthropic_to_responses_multimodal_cell_is_full",
    ),
    (
        "r3-17-gemini-multimodal-cell",
        "proxy::direct_execution_regression::gemini_to_responses_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-openai-structured-cell",
        "proxy::direct_execution_regression::openai_to_responses_structured_output_cell_is_full",
    ),
    (
        "r3-17-responses-structured-cell",
        "proxy::direct_execution_regression::responses_to_responses_structured_output_cell_is_full",
    ),
    (
        "r3-17-anthropic-structured-cell",
        "proxy::direct_execution_regression::anthropic_to_responses_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-gemini-structured-cell",
        "proxy::direct_execution_regression::gemini_to_responses_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-17-tools-reject",
        "proxy::direct_execution_regression::responses_target_rejects_invalid_or_forced_nonportable_tools_before_credentials",
    ),
    (
        "r3-17-reasoning-reject",
        "proxy::direct_execution_regression::responses_target_rejects_reasoning_conflicts_before_credentials",
    ),
    (
        "r3-17-multimodal-reject",
        "proxy::direct_execution_regression::responses_target_rejects_all_unportable_media_before_credentials",
    ),
    (
        "r3-17-structured-reject",
        "proxy::direct_execution_regression::responses_target_rejects_invalid_structured_outputs_before_credentials",
    ),
];

fn validate_r317_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R317_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R3.17 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R3.17 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R318_EXECUTABLE_EVIDENCE: [(&str, &str); 38] = [
    (
        "r3-18-fixture-scope",
        "proxy::direct_execution_regression::anthropic_target_fixtures_define_four_complete_protocols_and_reject_bad_overlays",
    ),
    (
        "r3-18-evidence-registry",
        "proxy::direct_execution_regression::anthropic_target_evidence_registry_covers_24_base_dimensions_and_16_advanced_cells",
    ),
    (
        "r3-18-materializer",
        "proxy::direct_execution_regression::anthropic_target_materializes_native_requests_for_all_public_downstreams_and_modes",
    ),
    (
        "r3-18-source-check",
        "controller::provider::tests::anthropic_check_request_uses_messages_and_version_header",
    ),
    (
        "r3-18-openai-base",
        "proxy::direct_execution_regression::openai_to_anthropic_base_cell_success_is_verified",
    ),
    (
        "r3-18-responses-base",
        "proxy::direct_execution_regression::responses_to_anthropic_base_cell_success_is_verified",
    ),
    (
        "r3-18-anthropic-base",
        "proxy::direct_execution_regression::anthropic_to_anthropic_base_cell_success_is_verified",
    ),
    (
        "r3-18-gemini-base",
        "proxy::direct_execution_regression::gemini_to_anthropic_base_cell_success_is_verified",
    ),
    (
        "r3-18-openai-upstream-error",
        "proxy::direct_execution_regression::openai_to_anthropic_base_request_is_verified",
    ),
    (
        "r3-18-responses-upstream-error",
        "proxy::direct_execution_regression::responses_to_anthropic_base_request_is_verified",
    ),
    (
        "r3-18-anthropic-upstream-error",
        "proxy::direct_execution_regression::anthropic_to_anthropic_base_request_is_verified",
    ),
    (
        "r3-18-gemini-upstream-error",
        "proxy::direct_execution_regression::gemini_to_anthropic_base_request_is_verified",
    ),
    (
        "r3-18-cancellation",
        "proxy::direct_execution_regression::anthropic_target_precommit_client_cancellation_returns_499_and_releases_once",
    ),
    (
        "r3-18-stream-success-terminal",
        "proxy::direct_execution_regression::anthropic_stream_message_stop_closes_hanging_upstream_for_all_downstreams",
    ),
    (
        "r3-18-stream-terminal-error",
        "proxy::direct_execution_regression::anthropic_stream_error_is_raw_same_wire_and_one_native_terminal_cross_wire",
    ),
    (
        "r3-18-stream-eof",
        "proxy::direct_execution_regression::anthropic_stream_eof_emits_one_native_error_and_preserves_partial_usage",
    ),
    (
        "r3-18-non-stream-fail-closed",
        "proxy::direct_execution_regression::anthropic_unknown_non_stream_terminal_fails_closed_cross_wire",
    ),
    (
        "r3-18-route-boundary",
        "proxy::router::tests::anthropic_public_surface_exposes_only_messages_and_local_models",
    ),
    (
        "r3-18-openai-tools-cell",
        "proxy::direct_execution_regression::openai_to_anthropic_tools_cell_is_full",
    ),
    (
        "r3-18-responses-tools-cell",
        "proxy::direct_execution_regression::responses_to_anthropic_tools_cell_is_full",
    ),
    (
        "r3-18-anthropic-tools-cell",
        "proxy::direct_execution_regression::anthropic_to_anthropic_tools_cell_is_full",
    ),
    (
        "r3-18-gemini-tools-cell",
        "proxy::direct_execution_regression::gemini_to_anthropic_tools_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-openai-reasoning-cell",
        "proxy::direct_execution_regression::openai_to_anthropic_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-responses-reasoning-cell",
        "proxy::direct_execution_regression::responses_to_anthropic_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-anthropic-reasoning-cell",
        "proxy::direct_execution_regression::anthropic_to_anthropic_reasoning_cell_is_full",
    ),
    (
        "r3-18-gemini-reasoning-cell",
        "proxy::direct_execution_regression::gemini_to_anthropic_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-openai-multimodal-cell",
        "proxy::direct_execution_regression::openai_to_anthropic_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-responses-multimodal-cell",
        "proxy::direct_execution_regression::responses_to_anthropic_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-anthropic-multimodal-cell",
        "proxy::direct_execution_regression::anthropic_to_anthropic_multimodal_cell_is_full",
    ),
    (
        "r3-18-gemini-multimodal-cell",
        "proxy::direct_execution_regression::gemini_to_anthropic_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-openai-structured-cell",
        "proxy::direct_execution_regression::openai_to_anthropic_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-responses-structured-cell",
        "proxy::direct_execution_regression::responses_to_anthropic_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-anthropic-structured-cell",
        "proxy::direct_execution_regression::anthropic_to_anthropic_structured_output_cell_is_full",
    ),
    (
        "r3-18-gemini-structured-cell",
        "proxy::direct_execution_regression::gemini_to_anthropic_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-18-tools-reject",
        "proxy::direct_execution_regression::anthropic_tool_invalid_references_and_forced_nonportable_are_zero_call",
    ),
    (
        "r3-18-reasoning-reject",
        "proxy::direct_execution_regression::gemini_positive_thinking_budget_to_anthropic_is_zero_call",
    ),
    (
        "r3-18-multimodal-reject",
        "proxy::direct_execution_regression::unportable_multimodal_inputs_to_anthropic_are_zero_call",
    ),
    (
        "r3-18-structured-reject",
        "proxy::direct_execution_regression::invalid_structured_outputs_to_anthropic_are_zero_call",
    ),
];

fn validate_r318_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R318_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R3.18 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R3.18 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R319_EXECUTABLE_EVIDENCE: [(&str, &str); 32] = [
    (
        "r3-19-base-registry",
        "proxy::direct_execution_regression::r3_19_gemini_target_evidence_registry_covers_exactly_24_base_dimensions",
    ),
    (
        "r3-19-openai-base",
        "proxy::direct_execution_regression::openai_to_gemini_base_cell_is_verified",
    ),
    (
        "r3-19-responses-base",
        "proxy::direct_execution_regression::responses_to_gemini_base_cell_is_verified",
    ),
    (
        "r3-19-anthropic-base",
        "proxy::direct_execution_regression::anthropic_to_gemini_base_cell_is_verified",
    ),
    (
        "r3-19-gemini-base",
        "proxy::direct_execution_regression::gemini_to_gemini_base_cell_is_verified",
    ),
    (
        "r3-19-advanced-registry",
        "proxy::direct_execution_regression::r3_19_gemini_advanced_evidence_registry_has_16_unique_cells_and_4_full_12_loss",
    ),
    (
        "r3-19-openai-tools-cell",
        "proxy::direct_execution_regression::openai_to_gemini_tools_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-responses-tools-cell",
        "proxy::direct_execution_regression::responses_to_gemini_tools_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-anthropic-tools-cell",
        "proxy::direct_execution_regression::anthropic_to_gemini_tools_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-gemini-tools-cell",
        "proxy::direct_execution_regression::gemini_to_gemini_tools_cell_is_full",
    ),
    (
        "r3-19-openai-reasoning-cell",
        "proxy::direct_execution_regression::openai_to_gemini_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-responses-reasoning-cell",
        "proxy::direct_execution_regression::responses_to_gemini_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-anthropic-reasoning-cell",
        "proxy::direct_execution_regression::anthropic_to_gemini_reasoning_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-gemini-reasoning-cell",
        "proxy::direct_execution_regression::gemini_to_gemini_reasoning_cell_is_full",
    ),
    (
        "r3-19-openai-multimodal-cell",
        "proxy::direct_execution_regression::openai_to_gemini_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-responses-multimodal-cell",
        "proxy::direct_execution_regression::responses_to_gemini_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-anthropic-multimodal-cell",
        "proxy::direct_execution_regression::anthropic_to_gemini_multimodal_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-gemini-multimodal-cell",
        "proxy::direct_execution_regression::gemini_to_gemini_multimodal_cell_is_full",
    ),
    (
        "r3-19-openai-structured-cell",
        "proxy::direct_execution_regression::openai_to_gemini_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-responses-structured-cell",
        "proxy::direct_execution_regression::responses_to_gemini_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-anthropic-structured-cell",
        "proxy::direct_execution_regression::anthropic_to_gemini_structured_output_cell_has_typed_controlled_loss",
    ),
    (
        "r3-19-gemini-structured-cell",
        "proxy::direct_execution_regression::gemini_to_gemini_structured_output_cell_is_full",
    ),
    (
        "r3-19-tools-reject",
        "proxy::direct_execution_regression::r3_19_invalid_tools_and_unsigned_history_are_precredential_zero_call",
    ),
    (
        "r3-19-reasoning-reject",
        "proxy::direct_execution_regression::r3_19_invalid_reasoning_controls_are_precredential_zero_call",
    ),
    (
        "r3-19-multimodal-reject",
        "proxy::direct_execution_regression::r3_19_invalid_multimodal_inputs_are_precredential_zero_call",
    ),
    (
        "r3-19-structured-reject",
        "proxy::direct_execution_regression::r3_19_invalid_structured_outputs_are_precredential_zero_call",
    ),
    (
        "r3-19-profile-equivalence",
        "proxy::direct_execution_regression::r3_19_gemini_and_vertex_profiles_execute_equivalent_generate_and_stream_contracts",
    ),
    (
        "r3-19-profile-registry",
        "proxy::direct_execution_regression::r3_19_gemini_vertex_profile_evidence_registry_covers_all_four_operations",
    ),
    (
        "r3-19-source-check",
        "controller::provider::tests::gemini_and_vertex_source_check_send_shared_minimal_contract_once",
    ),
    (
        "r3-19-route-boundary",
        "proxy::router::tests::r3_19_gemini_public_surface_aliases_methods_and_prohibited_products_are_closed",
    ),
    (
        "r3-19-count-tokens",
        "proxy::direct_execution_regression::r3_19_count_tokens_two_legal_shapes_use_gemini_and_vertex_once_without_usage",
    ),
    (
        "r3-19-count-tokens-reject",
        "proxy::direct_execution_regression::r3_19_count_tokens_invalid_shapes_and_incompatible_source_are_precredential_zero_call",
    ),
];

fn validate_r319_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R319_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R3.19 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R3.19 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R44_EXECUTABLE_EVIDENCE: [(&str, &str); 12] = [
    (
        "r4-4-diagnostic-domain",
        "domain::request_evidence::diagnostic::tests::full_contract_budget_is_partitioned_and_caps_at_128",
    ),
    (
        "r4-4-relational-security",
        "proxy::record_evidence_regression::transform_diagnostic_timeline_is_relational_bounded_payload_free_and_scope_closed",
    ),
    (
        "r4-4-sqlite-migration",
        "database::r4_4_migration_tests::sqlite_r44_clean_populated_constraints_cascade_and_up_down_up_are_exact",
    ),
    (
        "r4-4-postgres-migration",
        "database::r4_4_migration_tests::postgres_r44_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-4-envelope-transaction",
        "database::request_record::tests::postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract",
    ),
    (
        "r4-4-writer-runtime",
        "service::request_evidence::writer::tests::postgres_writer_concurrency_retry_recovery_and_metrics_contract",
    ),
    (
        "r4-4-request-transform-runtime",
        "proxy::direct_execution_regression::request_transform_explicit_reject_persists_before_zero_upstream_calls",
    ),
    (
        "r4-4-non-stream-transform-runtime",
        "proxy::direct_execution_regression::cross_wire_non_stream_minor_loss_is_persisted_without_payload",
    ),
    (
        "r4-4-stream-transform-runtime",
        "proxy::direct_execution_regression::cross_wire_stream_response_idle_timeout_preserves_only_formed_transform_facts",
    ),
    (
        "r4-4-transform-log-security",
        "cargo run -p cyder-api --bin log_lint",
    ),
    (
        "r4-4-manager-diagnostics",
        "controller::request_record::tests::http_diagnostics_returns_bounded_ordered_typed_and_safe_union",
    ),
    (
        "r4-4-record-transform-workbench",
        "node --test front/tests/record-diagnostics-state.test.mjs front/tests/record-diagnostics-view.test.mjs front/tests/record-workbench.test.mjs",
    ),
];

fn validate_r44_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R44_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.4 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.4 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R45_EXECUTABLE_EVIDENCE: [(&str, &str); 14] = [
    (
        "r4-5-artifact-config",
        "config::loader::tests::request_artifact_defaults_yaml_and_resolved_root_match_the_contract",
    ),
    (
        "r4-5-sqlite-migration",
        "database::r4_5_migration_tests::sqlite_r45_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-5-postgres-migration",
        "database::r4_5_migration_tests::postgres_r45_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-5-envelope-artifact-transaction",
        "database::request_record::tests::postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract",
    ),
    (
        "r4-5-local-path-safety",
        "local::store::tests::production_local_backend_uses_only_nofollow_dirfd_primitives",
    ),
    (
        "r4-5-writer-resource-boundary",
        "service::artifact::writer::tests::item_and_plaintext_admission_are_immediate_bounded_and_raii_released",
    ),
    (
        "r4-5-reader-integrity",
        "service::artifact::reader::tests::same_size_hash_corruption_withholds_tail_marks_corrupt_and_next_open_is_stable",
    ),
    (
        "r4-5-orphan-reconciliation",
        "service::artifact::reconciler::tests::finalized_orphan_is_deleted_only_after_database_confirms_absence",
    ),
    (
        "r4-5-four-wire-request-artifacts",
        "proxy::direct_execution_regression::request_record_generation_protocol_matrix_persists_one_typed_target_per_cell",
    ),
    (
        "r4-5-terminal-finalization",
        "service::request_evidence::handle::tests::terminal_hook_and_response_finish_before_ordered_artifact_finalization",
    ),
    (
        "r4-5-manager-artifact-metadata",
        "controller::request_record::tests::artifact_metadata_is_canonical_bounded_and_never_exposes_locator_or_body",
    ),
    (
        "r4-5-manager-artifact-content",
        "controller::request_record::tests::artifact_content_maps_all_preflight_failures_to_numeric_safe_errors",
    ),
    (
        "r4-5-record-payload-workbench",
        "node --test front/tests/record-payload.test.mjs front/tests/auth-boundary.test.mjs front/tests/record-workbench.test.mjs",
    ),
    (
        "r4-5-request-artifact-log-security",
        "cargo run -p cyder-api --bin log_lint",
    ),
];

fn validate_r45_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R45_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.5 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.5 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R46_EXECUTABLE_EVIDENCE: [(&str, &str); 14] = [
    (
        "r4-6-artifact-config",
        "config::loader::tests::request_artifact_plaintext_budget_covers_request_and_decoded_response_limits",
    ),
    (
        "r4-6-sqlite-migration",
        "database::r4_6_migration_tests::sqlite_r46_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-6-postgres-migration",
        "database::r4_6_migration_tests::postgres_r46_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-6-envelope-artifact-transaction",
        "database::request_record::tests::postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract",
    ),
    (
        "r4-6-plaintext-reservation",
        "service::artifact::writer::tests::plaintext_reservation_transfers_to_capture_without_double_counting",
    ),
    (
        "r4-6-four-wire-response-artifacts",
        "proxy::direct_execution_regression::request_record_generation_protocol_matrix_persists_one_typed_target_per_cell",
    ),
    (
        "r4-6-actual-sse-boundary",
        "proxy::direct_execution_regression::non_stream_request_with_actual_sse_records_streaming_without_response_artifacts",
    ),
    (
        "r4-6-four-protocol-finite-error",
        "proxy::direct_execution_regression::four_public_protocols_capture_finite_gateway_decode_errors_once",
    ),
    (
        "r4-6-actual-transform-context",
        "controller::request_record::tests::http_diagnostics_ignores_stream_request_intent_for_finite_actual_response",
    ),
    (
        "r4-6-manager-artifact-v2",
        "controller::request_record::tests::artifact_metadata_is_canonical_bounded_and_never_exposes_locator_or_body",
    ),
    (
        "r4-6-manager-content-precedence",
        "controller::request_record::tests::artifact_content_maps_all_preflight_failures_to_numeric_safe_errors",
    ),
    (
        "r4-6-manager-openapi",
        "controller::request_record::tests::manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts",
    ),
    (
        "r4-6-record-payload-workbench",
        "node --test front/tests/record-payload.test.mjs front/tests/auth-boundary.test.mjs front/tests/record-workbench.test.mjs",
    ),
    (
        "r4-6-response-artifact-log-security",
        "cargo run -p cyder-api --bin log_lint",
    ),
];

fn validate_r46_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R46_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.6 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.6 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R47_EXECUTABLE_EVIDENCE: [(&str, &str); 16] = [
    (
        "r4-7-artifact-config",
        "config::loader::tests::proxy_request_response_limits_use_generated_and_runtime_defaults",
    ),
    (
        "r4-7-sqlite-migration",
        "database::r4_7_migration_tests::sqlite_r47_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-7-postgres-migration",
        "database::r4_7_migration_tests::postgres_r47_clean_populated_constraints_cascade_rollback_and_up_down_up_are_exact",
    ),
    (
        "r4-7-envelope-artifact-transaction",
        "database::request_record::tests::postgres_v11_persist_envelope_matches_atomic_idempotent_race_contract",
    ),
    (
        "r4-7-incremental-single-member",
        "service::artifact::local::writer::tests::incremental_stream_is_byte_identical_to_one_shot_single_member_gzip",
    ),
    (
        "r4-7-stream-writer-resource-boundary",
        "service::artifact::writer::tests::stream_batches_are_ordered_single_member_and_idle_session_releases_worker",
    ),
    (
        "r4-7-raw-sse-records",
        "utils::sse::tests::raw_record_order_and_bytes_are_invariant_across_chunk_boundaries",
    ),
    (
        "r4-7-atomic-stream-commit",
        "proxy::runtime::transport::stream::tests::streaming_facts_are_committed_before_the_worker_is_released",
    ),
    (
        "r4-7-four-wire-stream-artifacts",
        "proxy::direct_execution_regression::request_record_generation_protocol_matrix_persists_one_typed_target_per_cell",
    ),
    (
        "r4-7-stream-failure-limit-matrix",
        "proxy::direct_execution_regression::artifact_capture_failure_does_not_disable_downstream_body_limit",
    ),
    (
        "r4-7-partial-timeout",
        "proxy::direct_execution_regression::stream_first_byte_timeout_records_two_empty_partial_artifacts",
    ),
    (
        "r4-7-manager-artifact-v3",
        "controller::request_record::tests::artifact_metadata_is_canonical_bounded_and_never_exposes_locator_or_body",
    ),
    (
        "r4-7-manager-gzip-content",
        "controller::request_record::tests::artifact_content_always_streams_stored_gzip_with_safe_headers",
    ),
    (
        "r4-7-manager-openapi",
        "controller::request_record::tests::manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts",
    ),
    (
        "r4-7-record-payload-workbench",
        "node --test front/tests/record-payload.test.mjs front/tests/record-workbench.test.mjs",
    ),
    (
        "r4-7-stream-artifact-log-security",
        "cargo run -p cyder-api --bin log_lint",
    ),
];

fn validate_r47_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R47_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.7 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.7 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R48_EXECUTABLE_EVIDENCE: [(&str, &str); 15] = [
    (
        "r4-8-artifact-config",
        "config::loader::tests::request_artifact_local_and_s3_yaml_are_discriminated_and_redacted",
    ),
    (
        "r4-8-sqlite-migration",
        "database::r4_8_migration_tests::sqlite_r48_clean_populated_constraints_transaction_cascade_and_up_down_up_are_exact",
    ),
    (
        "r4-8-postgres-migration",
        "database::r4_8_migration_tests::postgres_r48_clean_populated_constraints_transaction_cascade_and_up_down_up_are_exact",
    ),
    (
        "r4-8-backend-switch-guard",
        "database::request_record::tests::sqlite_artifact_backend_guard_rejects_only_a_different_selected_backend",
    ),
    (
        "r4-8-s3-startup-gate",
        "cyder_object_store::s3::startup::tests::startup_gate_runs_all_probes_in_order_and_cleans_temporary_resources",
    ),
    (
        "r4-8-local-s3-conformance",
        "service::artifact::reader::tests::in_memory_test_support_covers_artifact_finite_stream_reader_integrity_evidence_and_reconcile",
    ),
    (
        "r4-8-s3-reconciliation",
        "service::artifact::reconciler::tests::s3_generic_scan_reconciles_probe_multipart_final_orphan_and_preserves_db_reference",
    ),
    (
        "r4-8-minio-object-store-conformance",
        "cyder_object_store::s3::minio_conformance::fixed_minio_object_store_conformance",
    ),
    (
        "r4-8-minio-artifact-end-to-end",
        "service::artifact::s3::minio_conformance::fixed_minio_artifact_end_to_end",
    ),
    (
        "r4-8-four-wire-backend-equivalence",
        "proxy::direct_execution_regression::request_record_generation_protocol_matrix_persists_one_typed_target_per_cell",
    ),
    (
        "r4-8-manager-artifact-v4-runtime",
        "controller::request_record::tests::artifact_runtime_projection_is_frozen_low_cardinality_and_rejects_queries",
    ),
    (
        "r4-8-manager-openapi",
        "controller::request_record::tests::manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts",
    ),
    (
        "r4-8-record-payload-v4",
        "node --test front/tests/record-payload.test.mjs front/tests/record-workbench.test.mjs",
    ),
    (
        "r4-8-artifact-log-security",
        "cargo run -p cyder-api --bin log_lint",
    ),
    (
        "r4-8-artifact-persistence-security",
        "cargo run -p cyder-api --bin persistence_boundary_lint",
    ),
];

fn validate_r48_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R48_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.8 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.8 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

const REQUIRED_R49_EXECUTABLE_EVIDENCE: [(&str, &str); 7] = [
    (
        "r4-9-worker-transport-resource",
        "node --test front/tests/auth-boundary.test.mjs front/tests/manager-artifact-transport.test.mjs front/tests/record-payload-analysis-worker.test.mjs",
    ),
    (
        "r4-9-json-analysis",
        "node --test front/tests/record-payload-analysis-json.test.mjs",
    ),
    (
        "r4-9-search-analysis",
        "node --test front/tests/record-payload-analysis-search.test.mjs",
    ),
    (
        "r4-9-sse-analysis",
        "node --test front/tests/record-payload-analysis-sse.test.mjs",
    ),
    (
        "r4-9-state-workbench",
        "node --test front/tests/record-payload-analysis-state.test.mjs front/tests/record-payload-workbench.test.mjs front/tests/record-payload.test.mjs",
    ),
    (
        "r4-9-output-boundary",
        "node --test front/tests/record-payload-output.test.mjs",
    ),
    (
        "r4-9-worker-security",
        "node --test front/tests/record-payload-worker-asset.test.mjs front/tests/web-security-build.test.mjs",
    ),
];

fn validate_r49_executable_evidence(evidence: &HashMap<&str, &Evidence>) -> Result<(), String> {
    for (id, reference) in REQUIRED_R49_EXECUTABLE_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R4.9 requires executable evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R4.9 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}
