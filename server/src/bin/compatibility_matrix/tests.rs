#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL_SOURCE: &str = include_str!("../../../../docs/protocol-compatibility.yaml");
    const CI_WORKFLOW: &str = include_str!("../../../../.github/workflows/ci.yml");

    fn canonical_matrix() -> CompatibilityMatrix {
        serde_yaml::from_str(CANONICAL_SOURCE).expect("canonical matrix should parse")
    }

    #[test]
    fn canonical_matrix_is_valid_and_deterministic() {
        let matrix = canonical_matrix();
        validate_matrix(&matrix).expect("canonical matrix should validate");
        let rendered = render_markdown(&matrix);
        assert_eq!(rendered, render_markdown(&matrix));
        assert!(rendered.contains(
            "Source/Profile terminology inside those rows describes the contract proved at that release"
        ));
    }

    #[test]
    fn missing_downstream_error_protocol_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.downstream_error_contracts.protocols.pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly 4 protocols")
        );
    }

    #[test]
    fn duplicate_downstream_error_protocol_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.downstream_error_contracts.protocols[1].downstream_protocol =
            DownstreamProtocol::Openai;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("DownstreamProtocol::ALL with no duplicates")
        );
    }

    #[test]
    fn retired_ollama_values_and_fifth_upstream_are_rejected() {
        let invalid_upstream = CANONICAL_SOURCE.replacen(
            "  - GEMINI\n\ndownstream_error_contracts:",
            "  - GEMINI\n  - OLLAMA\n\ndownstream_error_contracts:",
            1,
        );
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&invalid_upstream).is_err());

        let invalid_channel = CANONICAL_SOURCE.replacen(
            "  - channel_type: OPENAI\n    rules_version: 2",
            "  - channel_type: OLLAMA\n    rules_version: 2",
            1,
        );
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&invalid_channel).is_err());

        let invalid_cell = CANONICAL_SOURCE.replacen(
            "  - downstream: OPENAI\n    upstream: OPENAI",
            "  - downstream: OPENAI\n    upstream: OLLAMA",
            1,
        );
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&invalid_cell).is_err());

        let mut matrix = canonical_matrix();
        matrix.upstream_protocols.push(UpstreamProtocol::Openai);
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exact four runtime protocols")
        );
    }

    #[test]
    fn downstream_error_code_path_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.downstream_error_contracts.protocols[0].stable_code_path = "code".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("invalid envelope, path, header, or evidence list")
        );
    }

    #[test]
    fn downstream_error_contract_missing_test_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.downstream_error_contracts.protocols[0]
            .evidence
            .pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("invalid envelope, path, header, or evidence list")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "error-contract-router");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("require evidence 'error-contract-router'")
        );
    }

    #[test]
    fn downstream_error_scope_and_router_drift_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .downstream_error_contracts
            .scope
            .before_headers_committed = false;
        assert!(validate_matrix(&matrix).unwrap_err().contains("scope"));

        let mut matrix = canonical_matrix();
        matrix.downstream_error_contracts.router_rejections[1].required_header = None;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("404, 405, and Allow")
        );
    }

    #[test]
    fn r3_7_stream_owner_and_four_protocol_resource_evidence_are_required() {
        let mut matrix = canonical_matrix();
        matrix
            .downstream_error_contracts
            .scope
            .after_headers_committed_owners
            .retain(|owner| owner != "R3.7");
        assert!(validate_matrix(&matrix).unwrap_err().contains("scope"));

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "stream-resource-postcommit-four-protocol");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("require evidence 'stream-resource-postcommit-four-protocol'")
        );

        let mut matrix = canonical_matrix();
        let item = matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "response-limit-decoded-four-protocol")
            .expect("decoded response evidence");
        item.reference = "wrong-test".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference stable automated test")
        );
    }

    #[test]
    fn missing_generation_cell_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells.pop();
        assert!(validate_matrix(&matrix).unwrap_err().contains("4x4=16"));
    }

    #[test]
    fn r72_usage_contract_registry_and_32_cells_are_closed() {
        let matrix = canonical_matrix();
        assert_eq!(matrix.usage_fact_contract.fields.len(), 10);
        assert_eq!(matrix.generation_usage_cells.len(), 32);
        assert_eq!(matrix.usage_fact_contract.schema_version, 1);
        assert_eq!(matrix.usage_fact_contract.evidence_schema_version, 16);
        assert_eq!(matrix.usage_fact_contract.diagnostic_schema_version, 5);

        let mut matrix = canonical_matrix();
        matrix.usage_fact_contract.fields[0].key = "token.custom".to_string();
        let error = validate_matrix(&matrix).unwrap_err();
        assert!(
            error.contains("closed registry"),
            "unexpected UsageFact registry validation error: {error}"
        );

        let mut matrix = canonical_matrix();
        matrix.generation_usage_cells.pop();
        assert!(validate_matrix(&matrix).unwrap_err().contains("4x4x2=32"));

        let mut matrix = canonical_matrix();
        matrix.generation_usage_cells[0].downstream_projection =
            UsageProjectionBehavior::OmittedInexact;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("projection behavior")
        );

        let mut matrix = canonical_matrix();
        matrix.utilities[3].usage_fact_behavior = UtilityUsageFactBehavior::DispatchedBillable;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("runtime utility contract")
        );
    }

    #[test]
    fn r72_executable_evidence_reference_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r7-2-generation-usage-32-cells")
            .expect("R7.2 generation usage evidence")
            .reference = "wrong-test".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference stable automated test")
        );
    }

    #[test]
    fn duplicate_generation_cell_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[1] = matrix.generation_cells[0].clone();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("duplicate generation cell")
        );
    }

    #[test]
    fn illegal_status_is_rejected_during_yaml_parse() {
        let invalid = CANONICAL_SOURCE.replacen("status: verified", "status: imaginary", 1);
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&invalid).is_err());
    }

    #[test]
    fn missing_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[0]
            .base
            .non_stream_text
            .evidence
            .clear();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference evidence")
        );
    }

    #[test]
    fn retired_owner_is_rejected_and_final_owner_is_preserved() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[0].base.non_stream_text.owner = Some("R3.20".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );

        let matrix = canonical_matrix();
        assert!(
            matrix
                .transform_runtime_contract
                .advanced_cell_owners
                .is_empty()
        );
        assert_eq!(
            matrix.transform_runtime_contract.final_matrix_owner,
            "R3.21"
        );
    }

    #[test]
    fn transform_runtime_contract_drift_and_missing_evidence_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.transform_runtime_contract.diagnostics.payload_free = false;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("transform_runtime_contract must pin")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r3-15-target-stream-failure");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("requires evidence 'r3-15-target-stream-failure'")
        );
    }

    #[test]
    fn advanced_final_statuses_remove_owner_and_require_test_evidence() {
        let matrix = canonical_matrix();
        let evidence = validate_evidence(&matrix.evidence).expect("evidence should validate");
        let ids = vec!["r3-15-minor-loss-runtime".to_string()];
        for status in [
            AdvancedStatus::Full,
            AdvancedStatus::ControlledLoss,
            AdvancedStatus::ExplicitReject,
        ] {
            assert!(
                validate_assessment_evidence(
                    status.label(),
                    true,
                    &ids,
                    None,
                    Some("R3.16"),
                    &evidence,
                )
                .is_ok()
            );
        }
        assert!(
            validate_assessment_evidence(
                "advanced controlled loss",
                true,
                &ids,
                Some("R3.16"),
                Some("R3.16"),
                &evidence,
            )
            .unwrap_err()
            .contains("must not have an owner")
        );

        let code_only = vec!["reachable-materializers-without-cell-regression".to_string()];
        assert!(
            validate_assessment_evidence(
                "advanced explicit reject",
                true,
                &code_only,
                None,
                Some("R3.16"),
                &evidence,
            )
            .unwrap_err()
            .contains("requires test evidence")
        );
    }

    #[test]
    fn channel_definition_field_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.channels[0].apis[0].auth = "WRONG".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly mirror all ten")
        );
    }

    #[test]
    fn channel_definition_count_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.channels[0].allows_base_url_override = false;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly mirror all ten")
        );

        let mut matrix = canonical_matrix();
        matrix.channels.pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly mirror all ten")
        );
    }

    #[test]
    fn r316_advanced_status_and_executable_reference_drift_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[0].advanced.tools.status = AdvancedStatus::ControlledLoss;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.16 advanced cell")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r3-16-tools-direct")
            .expect("R3.16 tools evidence")
            .reference = "wrong-test".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference stable automated test")
        );
    }

    #[test]
    fn r317_base_advanced_owner_and_executable_reference_drift_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[1].base.non_stream_text.status = BaseStatus::Partial;
        matrix.generation_cells[1].base.non_stream_text.owner = Some("R3.17".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("representative cell")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[1].base.non_stream_text.owner = Some("R3.17".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[1].advanced.reasoning.status = AdvancedStatus::Full;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.17 advanced cell")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[13].advanced.tools.evidence.pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.17 advanced cell")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r3-17-openai-base")
            .expect("R3.17 base evidence")
            .reference = "wrong-test".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference stable automated test")
        );
    }

    #[test]
    fn r318_base_advanced_owner_and_executable_reference_drift_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[2].base.non_stream_text.status = BaseStatus::Partial;
        matrix.generation_cells[2].base.non_stream_text.owner = Some("R3.18".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("representative cell")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[2].base.non_stream_text.owner = Some("R3.18".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[2].advanced.tools.status = AdvancedStatus::ControlledLoss;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.18 advanced cell")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[14].advanced.tools.evidence.pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.18 advanced cell")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r3-18-openai-base")
            .expect("R3.18 base evidence")
            .reference = "wrong-test".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("must reference stable automated test")
        );
    }

    #[test]
    fn r319_missing_evidence_status_count_and_residual_owner_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r3-19-openai-base");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.19 requires executable evidence 'r3-19-openai-base'")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[3].advanced.tools.status = AdvancedStatus::Full;
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly 4 full and 12 controlled_loss")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[3].base.non_stream_text.status = BaseStatus::Partial;
        matrix.generation_cells[3].base.non_stream_text.owner = Some("R3.19".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("representative cell")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[3].advanced.tools.owner = Some("R3.19".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );

        let mut matrix = canonical_matrix();
        matrix
            .transform_runtime_contract
            .advanced_cell_owners
            .push(TransformAdvancedCellOwner {
                upstream_protocol: UpstreamProtocol::Gemini,
                owner: "R3.19".to_string(),
            });
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("transform_runtime_contract must pin")
        );
    }

    #[test]
    fn r44_missing_or_renamed_executable_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r4-4-diagnostic-domain");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R4.4 requires executable evidence 'r4-4-diagnostic-domain'")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r4-4-record-transform-workbench")
            .expect("R4.4 workbench evidence")
            .reference = "manual-only".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains(
            "R4.4 evidence 'r4-4-record-transform-workbench' must reference stable automated test"
        ));
    }

    #[test]
    fn r45_missing_or_renamed_executable_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r4-5-four-wire-request-artifacts");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R4.5 requires executable evidence 'r4-5-four-wire-request-artifacts'")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r4-5-record-payload-workbench")
            .expect("R4.5 Payload workbench evidence")
            .reference = "manual-only".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains(
            "R4.5 evidence 'r4-5-record-payload-workbench' must reference stable automated test"
        ));
    }

    #[test]
    fn r46_missing_or_renamed_executable_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r4-6-four-wire-response-artifacts");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R4.6 requires executable evidence 'r4-6-four-wire-response-artifacts'")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r4-6-record-payload-workbench")
            .expect("R4.6 Payload workbench evidence")
            .reference = "manual-only".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains(
            "R4.6 evidence 'r4-6-record-payload-workbench' must reference stable automated test"
        ));
    }

    #[test]
    fn r47_missing_or_renamed_executable_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r4-7-four-wire-stream-artifacts");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R4.7 requires executable evidence 'r4-7-four-wire-stream-artifacts'")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r4-7-record-payload-workbench")
            .expect("R4.7 Payload workbench evidence")
            .reference = "manual-only".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains(
            "R4.7 evidence 'r4-7-record-payload-workbench' must reference stable automated test"
        ));
    }

    #[test]
    fn r49_missing_or_renamed_executable_evidence_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r4-9-worker-transport-resource");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R4.9 requires executable evidence 'r4-9-worker-transport-resource'")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "r4-9-output-boundary")
            .expect("R4.9 output evidence")
            .reference = "manual-only".to_string();
        assert!(
            validate_matrix(&matrix).unwrap_err().contains(
                "R4.9 evidence 'r4-9-output-boundary' must reference stable automated test"
            )
        );
    }

    #[test]
    fn r319_utility_profile_and_surface_drift_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.utilities[3].allowed_upstreams = vec![UpstreamProtocol::Openai];
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("differs from the runtime utility contract")
        );

        let mut matrix = canonical_matrix();
        matrix.utilities[3].verification.evidence.remove(0);
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R3.19 countTokens utility")
        );

        let mut matrix = canonical_matrix();
        matrix.channels[2].apis[0].auth = "BEARER_API_KEY".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly mirror all ten")
        );

        let mut matrix = canonical_matrix();
        matrix.channels[2].apis.pop();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("exactly mirror all ten")
        );
    }

    #[test]
    fn r10_1_channel_contract_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.channel_contract.api_owner = "database_rows".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("code-owned API")
        );
    }

    #[test]
    fn r10_1_channel_contract_requires_current_evidence_and_owner() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .retain(|item| item.id != "r10-1-channel-planner");
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("r10-1-channel-planner")
        );

        let mut matrix = canonical_matrix();
        matrix.channel_contract.owner = "R10.2".to_string();
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("R10.3 Provider instance")
        );
    }

    #[test]
    fn generation_cells_have_no_retired_owner_and_utility_completion_has_no_owner() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[4].base.non_stream_text.owner = Some("R3.20".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );

        let mut matrix = canonical_matrix();
        matrix.utilities[3].verification.owner = Some("R3.17".to_string());
        assert!(
            validate_matrix(&matrix)
                .unwrap_err()
                .contains("complete and must not have an owner")
        );
    }

    #[test]
    fn schema_v8_and_retired_profile_fields_are_not_accepted() {
        let v7 = CANONICAL_SOURCE.replacen("schema_version: 9", "schema_version: 8", 1);
        let matrix = serde_yaml::from_str::<CompatibilityMatrix>(&v7)
            .expect("schema number should parse before validation");
        assert!(validate_matrix(&matrix).unwrap_err().contains("must be 9"));

        let legacy = CANONICAL_SOURCE
            .replacen("channels:", "upstream_source_profiles:", 1)
            .replacen("channel_type:", "profile_type:", 1);
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&legacy).is_err());
    }

    #[test]
    fn generated_markdown_drift_is_rejected() {
        let expected = render_markdown(&canonical_matrix());
        let drifted = format!("{expected}\nmanual edit\n");
        assert!(verify_rendered(&expected, &drifted).is_err());
    }

    #[test]
    fn write_and_check_modes_are_mutually_exclusive_and_required() {
        assert_eq!(
            parse_mode(["--write".to_string()].into_iter()).unwrap(),
            Mode::Write
        );
        assert_eq!(
            parse_mode(["--check".to_string()].into_iter()).unwrap(),
            Mode::Check
        );
        assert!(parse_mode(std::iter::empty()).is_err());
        assert!(parse_mode(["--write".to_string(), "--check".to_string()].into_iter()).is_err());
    }

    #[test]
    fn ci_workflow_parses_and_matrix_changes_trigger_locked_check() {
        serde_yaml::from_str::<serde_yaml::Value>(CI_WORKFLOW)
            .expect("CI workflow should be valid YAML");
        for required in [
            "Cargo.toml|Cargo.lock|server/*|crates/domain/*|crates/database/*|crates/transform/*|crates/object-store/*|config.example.yaml)",
            "docs/protocol-compatibility.yaml|docs/protocol-compatibility.md)",
            ".github/workflows/ci.yml)",
            "cargo check --locked --workspace --all-targets",
            "cargo test --locked --workspace",
            "scripts/schema_contract_check.py --backend sqlite",
            "scripts/schema_contract_check.py --backend postgres",
            "cargo run --locked -p cyder-api --bin compatibility_matrix -- --check",
        ] {
            assert!(
                CI_WORKFLOW.contains(required),
                "CI workflow is missing matrix trigger/check evidence: {required}"
            );
        }
    }
    #[test]
    fn r103_generation_cells_reject_missing_duplicate_and_false_capabilities() {
        for change in 0..5 {
            let mut matrix = canonical_matrix();
            match change {
                0 => { matrix.channel_generation_cells.pop(); }
                1 => { matrix.channel_generation_cells[1] = matrix.channel_generation_cells[0].clone(); }
                2 => { matrix.channel_generation_cells[0].json_schema = "supported".to_string(); }
                3 => { matrix.channel_generation_cells[3].typed_json_tool_history = "supported".to_string(); }
                _ => { matrix.channel_generation_cells[0].producer_profile = UsageProducerProfile::OpenAiGeneration; }
            }
            assert!(validate_matrix(&matrix).unwrap_err().contains("all 16 R10.3"));
        }
    }

    #[test]
    fn r103_envelope_and_frozen_versions_cannot_drift() {
        let mut matrix = canonical_matrix();
        matrix.r103_contract.clinepass_non_stream = "ordinary_flat_chat_completion".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains("ClinePass envelope"));
        let mut matrix = canonical_matrix();
        matrix.r103_contract.historical_rules_version = 2;
        assert!(validate_matrix(&matrix).unwrap_err().contains("frozen policy/version"));
        let mut matrix = canonical_matrix();
        matrix.evidence.iter_mut().find(|item| item.id == REQUIRED_R103_EVIDENCE[0].0).unwrap().reference = "unproved::test".to_string();
        assert!(validate_matrix(&matrix).unwrap_err().contains("stable automated test"));
    }

}
