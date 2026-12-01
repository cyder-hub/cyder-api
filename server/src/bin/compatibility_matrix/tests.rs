#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL_SOURCE: &str = include_str!("../../../../docs/protocol-compatibility.yaml");

    fn canonical_matrix() -> CompatibilityMatrix {
        serde_yaml::from_str(CANONICAL_SOURCE).expect("canonical matrix should parse")
    }

    #[test]
    fn canonical_matrix_is_current_resolvable_and_deterministic() {
        let matrix = canonical_matrix();
        validate_matrix(&matrix, &workspace_root().unwrap()).expect("matrix should validate");
        let rendered = render_markdown(&matrix);
        assert_eq!(rendered, render_markdown(&matrix));
        assert!(rendered.contains("Every evidence reference resolves to current source"));
        assert_eq!(matrix.channels.len(), ChannelType::ALL.len());
        assert_eq!(matrix.channels.len(), 19);
        assert!(rendered.contains("| CLIPROXYAPI | `chat_completions`"));
        assert!(rendered.contains("| SILICONFLOW | `images_generations`"));
        assert!(rendered.contains("| OPENROUTER | `images_generations`"));
        assert!(rendered.contains("| OPENCODE_ZEN | `generate_content`"));
        assert!(rendered.contains("| XAI | `images_generations`"));
        assert!(rendered.contains("| NEW_API | `rerank`"));
        assert!(rendered.contains("| OPENCODE_GO | `generate_content`"));
        assert!(rendered.contains("| COMMAND_CODE | `messages`"));
        assert!(rendered.contains("| OLLAMA_CLOUD | `chat_completions`"));
        assert!(rendered.contains("| OLLAMA_CLOUD | `responses`"));
        assert!(rendered.contains("| OLLAMA_CLOUD | `messages`"));
        assert!(rendered.contains("| OLLAMA_CLOUD | `rejected` | `not_inferred`"));
        assert!(rendered.contains("| OPENROUTER | `openrouter_json_generation_and_edit` | `native_chat_image_output`"));
        assert!(rendered.contains("| OPENCODE_ZEN | `rejected` | `not_inferred`"));
        assert!(rendered.contains("rerank-unknown"));
        assert!(rendered.contains("current 1.0 executable contract"));
        assert!(rendered.contains("Evidence `request_record + request_record_data + request_record_tool`"));
    }

    #[test]
    fn shrinking_the_published_inventory_is_rejected() {
        // The newest channel rows are validated against the runtime registry,
        // so dropping one cannot silently shrink the published inventory.
        let mut matrix = canonical_matrix();
        matrix.product_boundary.evidence_schema = "unknown".into();
        assert!(validate_matrix(&matrix, &workspace_root().unwrap()).unwrap_err().contains("product boundary"));

        let mut matrix = canonical_matrix();
        matrix.channels.pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("19 current channel types")
        );

        let mut matrix = canonical_matrix();
        matrix.image_generation.channels.pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("image contract")
        );

        let mut matrix = canonical_matrix();
        matrix
            .utilities
            .iter_mut()
            .find(|utility| utility.name == "rerank")
            .unwrap()
            .evidence
            .pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("utility contracts")
        );

        let mut matrix = canonical_matrix();
        matrix.usage.evidence.pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("usage contract")
        );
    }

    #[test]
    fn channel_registry_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.channels[0].apis.pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("runtime registry")
        );
    }

    #[test]
    fn missing_or_duplicate_generation_cell_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells.pop();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("4x4=16")
        );

        let mut matrix = canonical_matrix();
        matrix.generation_cells[1] = matrix.generation_cells[0].clone();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("unique")
        );
    }

    #[test]
    fn image_support_or_dispatch_drift_is_rejected() {
        let mut matrix = canonical_matrix();
        matrix.image_generation.max_business_dispatches = 2;
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("one dispatch")
        );

        let mut matrix = canonical_matrix();
        matrix.image_generation.channels[0].independent_images = "guessed".into();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("support/refusal")
        );
    }

    #[test]
    fn dangling_and_orphan_evidence_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix.generation_cells[0].evidence[0] = "missing".into();
        let error = validate_matrix(&matrix, &workspace_root().unwrap()).unwrap_err();
        assert!(error.contains("current evidence") || error.contains("closure mismatch"));

        let mut matrix = canonical_matrix();
        matrix.evidence.push(Evidence {
            id: "orphan".into(),
            kind: EvidenceKind::Document,
            reference: "docs/backend-architecture.md".into(),
            summary: "orphan evidence".into(),
        });
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("orphan")
        );
    }

    #[test]
    fn removed_test_reference_is_rejected_by_source_resolution() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "native-generation")
            .unwrap()
            .reference = "proxy::removed::test_that_no_longer_exists".into();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("exactly one current Rust test")
        );
    }

    #[test]
    fn unallowlisted_command_and_missing_browser_are_rejected() {
        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "workspace-gate")
            .unwrap()
            .reference = "cargo test maybe".into();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("not allowlisted")
        );

        let mut matrix = canonical_matrix();
        matrix
            .evidence
            .iter_mut()
            .find(|item| item.id == "native-browser-models")
            .unwrap()
            .reference = "front/tests/browser/missing.mjs".into();
        assert!(
            validate_matrix(&matrix, &workspace_root().unwrap())
                .unwrap_err()
                .contains("does not resolve")
        );
    }

    #[test]
    fn unknown_fields_and_retired_ollama_channel_are_parse_errors() {
        let unknown = format!("unknown: true\n{CANONICAL_SOURCE}");
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&unknown).is_err());
        let ollama = CANONICAL_SOURCE.replacen("channel_type: OPENAI", "channel_type: OLLAMA", 1);
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&ollama).is_err());
    }

    #[test]
    fn published_route_alias_policy_detail_and_duplicates_are_closed() {
        let mut matrix = canonical_matrix();
        matrix.routes[4].endpoints.remove(0);
        assert!(validate_matrix(&matrix, &workspace_root().unwrap())
            .unwrap_err().contains("public routes differ"));

        let mut matrix = canonical_matrix();
        matrix.routes[4].endpoints.push(RouteEndpoint {
            path: "/chat/completions".into(), method: "POST".into(),
            operation: RouteOperation::Conversation, policy: RouteProtocolPolicy::Openai,
        });
        assert!(validate_matrix(&matrix, &workspace_root().unwrap())
            .unwrap_err().contains("public routes differ"));

        let mut matrix = canonical_matrix();
        matrix.routes[0].endpoints[1].policy = RouteProtocolPolicy::Openai;
        assert!(validate_matrix(&matrix, &workspace_root().unwrap())
            .unwrap_err().contains("public routes differ"));

        let mut matrix = canonical_matrix();
        matrix.routes[1].endpoints.pop();
        assert!(validate_matrix(&matrix, &workspace_root().unwrap())
            .unwrap_err().contains("public routes differ"));

        let mut matrix = canonical_matrix();
        let duplicate = matrix.routes[0].endpoints[0].clone();
        matrix.routes[0].endpoints.push(duplicate);
        assert!(validate_matrix(&matrix, &workspace_root().unwrap())
            .unwrap_err().contains("duplicate public route"));

        let fifth_protocol = CANONICAL_SOURCE.replacen(
            "policy: AGGREGATE_MODELS", "policy: OLLAMA", 1,
        );
        assert!(serde_yaml::from_str::<CompatibilityMatrix>(&fifth_protocol).is_err());
    }

    #[test]
    fn mode_and_rendered_drift_checks_are_closed() {
        assert_eq!(parse_mode(["--write".into()].into_iter()).unwrap(), Mode::Write);
        assert_eq!(parse_mode(["--check".into()].into_iter()).unwrap(), Mode::Check);
        assert!(parse_mode([].into_iter()).is_err());
        assert!(verify_rendered("current", "stale").is_err());
    }
}
