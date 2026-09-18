const REQUIRED_R103_EVIDENCE: [(&str, &str); 15] = [
    (
        "r10-3-sixteen-non-stream-reasoning-and-two-tool-cells-preserve-financial-artifact-chain",
        "proxy::direct_execution_regression::generation::r103_advanced::r103_sixteen_non_stream_reasoning_and_two_tool_cells_preserve_financial_artifact_chain",
    ),
    (
        "r10-3-sixteen-stream-reasoning-and-two-tool-cells-preserve-financial-artifact-chain",
        "proxy::direct_execution_regression::generation::r103_advanced_stream::r103_sixteen_stream_reasoning_and_two_tool_cells_preserve_financial_artifact_chain",
    ),
    (
        "r10-3-sixteen-non-stream-cells-persist-financial-facts-and-exact-four-artifacts",
        "proxy::direct_execution_regression::generation::r103_channels::r103_sixteen_non_stream_cells_persist_financial_facts_and_exact_four_artifacts",
    ),
    (
        "r10-3-sixteen-stream-cells-persist-financial-facts-and-exact-four-artifacts",
        "proxy::direct_execution_regression::generation::r103_channels::r103_sixteen_stream_cells_persist_financial_facts_and_exact_four_artifacts",
    ),
    (
        "r10-3-clinepass-four-downstream-platform-and-malformed-envelopes-preserve-actual-financial-artifacts",
        "proxy::direct_execution_regression::generation::r103_clinepass_envelope::r103_clinepass_four_downstream_platform_and_malformed_envelopes_preserve_actual_financial_artifacts",
    ),
    (
        "r10-3-sixteen-cancelled-cells-preserve-reported-usage-settlement-and-partial-artifacts",
        "proxy::direct_execution_regression::generation::r103_failures::r103_sixteen_cancelled_cells_preserve_reported_usage_settlement_and_partial_artifacts",
    ),
    (
        "r10-3-sixteen-http-error-cells-preserve-dispatched-financial-artifact-facts",
        "proxy::direct_execution_regression::generation::r103_failures::r103_sixteen_http_error_cells_preserve_dispatched_financial_artifact_facts",
    ),
    (
        "r10-3-sixteen-premature-eof-cells-preserve-reported-financial-facts-and-exact-error-artifacts",
        "proxy::direct_execution_regression::generation::r103_failures::r103_sixteen_premature_eof_cells_preserve_reported_financial_facts_and_exact_error_artifacts",
    ),
    (
        "r10-3-sixteen-tool-history-cells-preserve-references-thought-or-refuse-unportable-json-results",
        "proxy::direct_execution_regression::generation::r103_history::r103_sixteen_tool_history_cells_preserve_references_thought_or_refuse_unportable_json_results",
    ),
    (
        "r10-3-sixteen-unsupported-audio-document-cells-refuse-before-dispatch-and-cost-evidence",
        "proxy::direct_execution_regression::generation::r103_media::r103_sixteen_unsupported_audio_document_cells_refuse_before_dispatch_and_cost_evidence",
    ),
    (
        "r10-3-thirty-two-image-cells-preserve-url-inline-images-and-exact-financial-artifacts",
        "proxy::direct_execution_regression::generation::r103_media::r103_thirty_two_image_cells_preserve_url_inline_images_and_exact_financial_artifacts",
    ),
    (
        "r10-3-sixteen-json-schema-cells-preserve-supported-schema-or-refuse-before-dispatch",
        "proxy::direct_execution_regression::generation::r103_schema::r103_sixteen_json_schema_cells_preserve_supported_schema_or_refuse_before_dispatch",
    ),
    (
        "r10-3-sixteen-concurrency-cells-reject-second-request-while-first-owns-lease",
        "proxy::direct_execution_regression::governance::r103::r103_sixteen_concurrency_cells_reject_second_request_while_first_owns_lease",
    ),
    (
        "r10-3-sixty-four-acl-expiry-rate-card-credit-cells-refuse-without-dispatch-or-financial-facts",
        "proxy::direct_execution_regression::governance::r103::r103_sixty_four_acl_expiry_rate_card_credit_cells_refuse_without_dispatch_or_financial_facts",
    ),
    (
        "r10-3-sixty-four-rpm-request-and-token-quota-cells-admit-once-then-refuse-second-dispatch",
        "proxy::direct_execution_regression::governance::r103::r103_sixty_four_rpm_request_and_token_quota_cells_admit_once_then_refuse_second_dispatch",
    ),
];

fn expected_r103_contract() -> R103Contract {
    R103Contract {
        owner: "R10.3".to_string(),
        config_structure_version: 2,
        historical_rules_version: 1,
        current_rules_version: 2,
        generation_policy: "mandatory_instance_default_and_disabled_generation_apis".to_string(),
        utility_policy: "independent_of_generation_policy".to_string(),
        same_wire_scope: "ordinary_eight_channels_preserve_existing_passthrough".to_string(),
        strict_response_profiles:
            "deepseek_three_apis_and_clinepass_chat_fail_closed_on_invalid_content".to_string(),
        clinepass_non_stream:
            "validate_boolean_success_true_then_decode_data_completion_and_observe_data_usage"
                .to_string(),
        clinepass_stream: "flat_sse_without_platform_envelope".to_string(),
        upstream_artifact: "original_bytes_including_non_stream_platform_envelope".to_string(),
        downstream_artifact: "actual_delivered_bytes_without_platform_envelope".to_string(),
        platform_cost: "not_an_internal_pricing_or_dispatch_authority".to_string(),
        verification_scope:
            "local_fixture_mock_sqlite_and_guarded_postgres_no_real_account_or_external_s3"
                .to_string(),
        evidence: REQUIRED_R103_EVIDENCE
            .iter()
            .map(|(id, _)| (*id).to_string())
            .collect(),
    }
}

fn expected_channel_generation_cells() -> Vec<ChannelGenerationCell> {
    let mut cells = Vec::new();
    for channel_type in [ChannelType::Deepseek, ChannelType::Clinepass] {
        for api in channel_type.definition().apis {
            for downstream in DownstreamProtocol::ALL {
                let api_id = api.id;
                let identity = cyder_domain::channel::ChannelApiIdentity {
                    channel_type,
                    api_id,
                };
                cells.push(ChannelGenerationCell {
                    channel_type,
                    api_id,
                    downstream,
                    producer_profile: UsageProducerProfile::for_channel_api(&identity)
                        .expect("declared generation profile"),
                    text_and_stream: "supported".to_string(),
                    thinking_and_two_tools: "supported_plain_thought".to_string(),
                    typed_json_tool_history: if downstream == DownstreamProtocol::Gemini
                        && api_id != ChannelApiId::Messages
                    {
                        "pre_dispatch_reject"
                    } else {
                        "supported"
                    }
                    .to_string(),
                    json_schema: if channel_type == ChannelType::Clinepass
                        || api_id == ChannelApiId::Responses
                    {
                        "supported"
                    } else {
                        "pre_dispatch_reject"
                    }
                    .to_string(),
                    url_and_inline_images: "supported_model_permission_is_remote".to_string(),
                    audio_and_documents: "pre_dispatch_reject".to_string(),
                    failure_eof_cancel: "preserve_actual_usage_and_terminal_failure".to_string(),
                    financial_artifacts: "exact_usage_cost_credit_and_four_original_artifacts"
                        .to_string(),
                    evidence: REQUIRED_R103_EVIDENCE
                        .iter()
                        .map(|(id, _)| (*id).to_string())
                        .collect(),
                });
            }
        }
    }
    cells
}

fn validate_r103_contract(
    contract: &R103Contract,
    cells: &[ChannelGenerationCell],
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    if contract != &expected_r103_contract() {
        return Err("r103_contract must pin frozen policy/version, strict profile, ClinePass envelope, original Artifact and local verification boundaries".to_string());
    }
    if cells != expected_channel_generation_cells() {
        return Err("channel_generation_cells must exactly pin all 16 R10.3 API/downstream cells, dedicated producers and supported/rejected feature boundaries".to_string());
    }
    for (id, reference) in REQUIRED_R103_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("R10.3 requires evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "R10.3 evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}
