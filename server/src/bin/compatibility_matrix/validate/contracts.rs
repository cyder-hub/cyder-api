fn validate_transform_runtime_contract(
    contract: &TransformRuntimeContract,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    if contract != &expected_transform_runtime_contract() {
        return Err(
            "transform_runtime_contract must pin the R3.15 passthrough, fail-closed, loss, header-boundary, internal-only diagnostic, R4.4 persistence, and R3.21 final-owner contract"
                .to_string(),
        );
    }
    for (id, reference) in REQUIRED_TRANSFORM_RUNTIME_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("transform_runtime_contract requires evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "transform runtime evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

fn expected_transform_runtime_contract() -> TransformRuntimeContract {
    TransformRuntimeContract {
        owner: "R3.15".to_string(),
        same_wire_behavior: "byte_preserving_passthrough".to_string(),
        same_wire_observation_failure: "observation_degraded".to_string(),
        cross_wire_pipeline: vec![
            "input_decode".to_string(),
            "unified_ir".to_string(),
            "target_encode".to_string(),
        ],
        cross_wire_failure_behavior: "fail_closed".to_string(),
        unknown_field_policy: UnknownFieldPolicy {
            ordinary_object_fields: "serde_default_silent_ignore".to_string(),
            unknown_tagged_semantics: "pre_send_explicit_reject".to_string(),
            registered_conflicts: "targeted_borrowed_value_check".to_string(),
            full_second_schema_audit: false,
            strict_target_contract_exception: "gemini_openai_recursive_closed_allowlist".to_string(),
        },
        loss_policy: TransformLossPolicy {
            minor: "controlled_loss_with_internal_fact".to_string(),
            major: "explicit_reject".to_string(),
            deterministic_text_downgrade: "fixture_backed_controlled_loss".to_string(),
        },
        header_boundary: TransformHeaderBoundary {
            before_commit: "downstream_native_error_envelope".to_string(),
            after_commit: "single_downstream_native_error_terminal_or_body_error".to_string(),
            normal_terminal_after_failure: false,
        },
        diagnostics: TransformDiagnosticsContract {
            visibility: "internal_only".to_string(),
            max_retained_facts: 32,
            overflow_accounted: true,
            payload_free: true,
            public_extensions: false,
        },
        persistence: TransformPersistenceContract {
            enabled: true,
            owner: "R4.4".to_string(),
        },
        advanced_cell_owners: Vec::new(),
        final_matrix_owner: "R3.21".to_string(),
        evidence: REQUIRED_TRANSFORM_RUNTIME_EVIDENCE
            .iter()
            .map(|(id, _)| (*id).to_string())
            .collect(),
    }
}

const REQUIRED_ERROR_EVIDENCE: [(&str, &str); 10] = [
    (
        "error-contract-unit",
        "proxy::error::response::tests::protocol_error_contracts_cover_all_116_proxy_and_8_router_combinations",
    ),
    (
        "error-contract-golden",
        "proxy::error_contract_regression::four_downstream_error_contracts_match_golden_fixtures",
    ),
    (
        "error-contract-router",
        "proxy::error_contract_regression::router_and_ingress_rejections_use_protocol_contracts",
    ),
    (
        "billing-error-contract",
        "proxy::error::response::tests::credit_balance_exhausted_has_exact_four_protocol_safe_detail_golden",
    ),
    (
        "billing-preflight-error-direct",
        "proxy::direct_execution_regression::four_public_downstream_metered_missing_binding_fails_before_upstream_send",
    ),
    (
        "response-limit-raw-four-protocol",
        "proxy::direct_execution_regression::four_public_protocols_use_existing_envelopes_for_non_stream_response_limit",
    ),
    (
        "response-limit-decoded-four-protocol",
        "proxy::direct_execution_regression::four_public_protocols_use_existing_envelopes_for_decoded_response_limit",
    ),
    (
        "response-encoding-four-protocol",
        "proxy::direct_execution_regression::four_public_protocols_reject_sse_encoding_before_headers",
    ),
    (
        "stream-resource-postcommit-four-protocol",
        "proxy::direct_execution_regression::four_public_protocols_terminate_body_on_sse_parser_failure",
    ),
    (
        "provider-error-hard-limit-four-protocol",
        "proxy::direct_execution_regression::four_public_protocols_preserve_bounded_provider_error_when_body_reaches_hard_limit",
    ),
];

fn validate_downstream_error_contracts(
    contracts: &DownstreamErrorContracts,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    let expected = expected_downstream_error_contracts();
    if contracts.scope != expected.scope {
        return Err(
            "downstream error scope must pin pre-commit handling, stream owners, and top-level upstream_error"
                .to_string(),
        );
    }
    if contracts.router_rejections != expected.router_rejections {
        return Err(
            "downstream error router rejections must exactly pin 404, 405, and Allow".to_string(),
        );
    }
    if contracts.protocols.len() != DownstreamProtocol::ALL.len() {
        return Err(format!(
            "downstream error contracts must contain exactly {} protocols, found {}",
            DownstreamProtocol::ALL.len(),
            contracts.protocols.len()
        ));
    }
    for (index, (contract, expected_contract)) in contracts
        .protocols
        .iter()
        .zip(expected.protocols.iter())
        .enumerate()
    {
        if contract.downstream_protocol != DownstreamProtocol::ALL[index] {
            return Err(
                "downstream error protocols must follow DownstreamProtocol::ALL with no duplicates"
                    .to_string(),
            );
        }
        if contract != expected_contract {
            return Err(format!(
                "downstream error contract for {:?} has an invalid envelope, path, header, or evidence list",
                contract.downstream_protocol
            ));
        }
    }

    for (id, reference) in REQUIRED_ERROR_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("downstream error contracts require evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test || item.reference != reference {
            return Err(format!(
                "downstream error evidence '{id}' must reference stable automated test '{reference}'"
            ));
        }
    }
    Ok(())
}

fn expected_downstream_error_contracts() -> DownstreamErrorContracts {
    let evidence = vec![
        "error-contract-unit".to_string(),
        "error-contract-golden".to_string(),
        "error-contract-router".to_string(),
        "billing-error-contract".to_string(),
        "billing-preflight-error-direct".to_string(),
        "response-limit-raw-four-protocol".to_string(),
        "response-limit-decoded-four-protocol".to_string(),
        "response-encoding-four-protocol".to_string(),
        "stream-resource-postcommit-four-protocol".to_string(),
        "provider-error-hard-limit-four-protocol".to_string(),
    ];
    DownstreamErrorContracts {
        scope: ErrorContractScope {
            before_headers_committed: true,
            after_headers_committed_owners: vec![
                "R3.7".to_string(),
                "R3.8".to_string(),
                "R3.15-R3.21".to_string(),
            ],
            upstream_error_location: ExtensionLocation::TopLevel,
        },
        router_rejections: vec![
            RouterRejectionContract {
                code: "route_not_found_error".to_string(),
                http_status: 404,
                required_header: None,
            },
            RouterRejectionContract {
                code: "method_not_allowed_error".to_string(),
                http_status: 405,
                required_header: Some("Allow".to_string()),
            },
        ],
        protocols: vec![
            ProtocolErrorContract {
                downstream_protocol: DownstreamProtocol::Openai,
                envelope: ErrorEnvelope::OpenaiError,
                stable_code_path: "error.code".to_string(),
                request_id_body_path: "absent".to_string(),
                request_id_headers: vec!["x-request-id".to_string()],
                upstream_error_path: "upstream_error".to_string(),
                evidence: evidence.clone(),
            },
            ProtocolErrorContract {
                downstream_protocol: DownstreamProtocol::Responses,
                envelope: ErrorEnvelope::OpenaiError,
                stable_code_path: "error.code".to_string(),
                request_id_body_path: "absent".to_string(),
                request_id_headers: vec!["x-request-id".to_string()],
                upstream_error_path: "upstream_error".to_string(),
                evidence: evidence.clone(),
            },
            ProtocolErrorContract {
                downstream_protocol: DownstreamProtocol::Anthropic,
                envelope: ErrorEnvelope::AnthropicError,
                stable_code_path: "error.code".to_string(),
                request_id_body_path: "request_id".to_string(),
                request_id_headers: vec!["x-request-id".to_string(), "request-id".to_string()],
                upstream_error_path: "upstream_error".to_string(),
                evidence: evidence.clone(),
            },
            ProtocolErrorContract {
                downstream_protocol: DownstreamProtocol::Gemini,
                envelope: ErrorEnvelope::GoogleRpcError,
                stable_code_path: "error.details.google_rpc_error_info.metadata.cyder_code"
                    .to_string(),
                request_id_body_path: "error.details.google_rpc_error_info.metadata.request_id"
                    .to_string(),
                request_id_headers: vec!["x-request-id".to_string()],
                upstream_error_path: "upstream_error".to_string(),
                evidence,
            },
        ],
    }
}

fn validate_evidence(items: &[Evidence]) -> Result<HashMap<&str, &Evidence>, String> {
    let mut indexed = HashMap::new();
    for item in items {
        if item.id.trim().is_empty()
            || item.reference.trim().is_empty()
            || item.summary.trim().is_empty()
        {
            return Err("evidence id, reference, and summary must be non-empty".to_string());
        }
        if indexed.insert(item.id.as_str(), item).is_some() {
            return Err(format!("duplicate evidence id '{}'", item.id));
        }
    }
    if indexed.is_empty() {
        return Err("at least one evidence record is required".to_string());
    }
    Ok(indexed)
}

fn validate_channel_contract(
    contract: &ChannelContract,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    const REQUIRED_EVIDENCE: [&str; 4] = [
        "r10-1-channel-definitions",
        "r10-1-channel-planner",
        "r10-1-generation-matrix",
        "r10-1-in-place-upgrade",
    ];
    if contract.owner != "R10.3"
        || contract.instance_owner != "provider_version"
        || contract.api_owner != "code_owned_channel_definition"
        || contract.api_mutability != "none"
        || contract.selection_order
            != [
                "instance_enabled".to_string(),
                "request_semantics".to_string(),
                "same_protocol".to_string(),
                "instance_default".to_string(),
                "lowest_controlled_loss".to_string(),
                "explicit_priority".to_string(),
            ]
        || !contract.no_retry_or_fallback
        || contract.credential_scope != "provider"
        || contract.credential_representation != "opaque"
        || contract.model_scope != "provider_owned_model"
        || contract.request_patch_scope != "provider_and_optional_model_per_request_contract"
        || contract.portable_state != "disabled"
        || contract.evidence != REQUIRED_EVIDENCE
    {
        return Err(
            "channel_contract must pin the R10.3 Provider instance, code-owned API, selection, credential, model, Patch, and Portable boundaries"
                .to_string(),
        );
    }
    for id in REQUIRED_EVIDENCE {
        let item = evidence
            .get(id)
            .ok_or_else(|| format!("channel_contract requires evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test {
            return Err(format!("channel_contract evidence '{id}' must be an executable test"));
        }
    }
    Ok(())
}

fn serialized_label(value: impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .expect("code-owned channel labels serialize")
        .as_str()
        .expect("code-owned channel labels are strings")
        .to_string()
}

fn expected_channels() -> Vec<ChannelCompatibilityContract> {
    ChannelType::ALL
        .into_iter()
        .map(|channel_type| {
            let definition = channel_type.definition();
            ChannelCompatibilityContract {
                channel_type,
                rules_version: definition.rules_version.0,
                credential_form: serialized_label(definition.credential_form),
                config_shape: serialized_label(definition.config_shape),
                default_base_url: definition.default_base_url.map(str::to_owned),
                allows_base_url_override: definition.allows_base_url_override,
                apis: definition
                    .apis
                    .iter()
                    .map(|api| ChannelApiCompatibilityContract {
                        api_id: api.id,
                        request_contract: serialized_label(api.request_contract),
                        operation: api.operation,
                        upstream_protocol: api.request_contract.wire_protocol(),
                        supports_streaming: api.supports_streaming,
                        default_generation: api.is_default_generation,
                        auth: serialized_label(api.auth),
                        endpoint: serialized_label(api.endpoint),
                        constraint_policy: serialized_label(api.constraint_policy),
                        response_adapter: serialized_label(api.response_adapter),
                    })
                    .collect(),
            }
        })
        .collect()
}

fn validate_channels(channels: &[ChannelCompatibilityContract]) -> Result<(), String> {
    let expected = expected_channels();
    if channels != expected {
        return Err(
            "channels must exactly mirror all ten code-owned ChannelType definitions and their 21 APIs"
                .to_string(),
        );
    }
    Ok(())
}

fn validate_routes(routes: &[RouteContract]) -> Result<(), String> {
    if routes != expected_routes() {
        return Err(
            "routes must exactly match the four public prefixes, aliases, methods, and endpoints"
                .to_string(),
        );
    }
    Ok(())
}

fn expected_routes() -> Vec<RouteContract> {
    vec![
        RouteContract {
            downstream_protocol: DownstreamProtocol::Openai,
            public_prefix: "/ai/openai".to_string(),
            versions: vec!["unversioned".to_string(), "v1".to_string()],
            unversioned_alias_target: "current_v1_semantics".to_string(),
            endpoints: vec![
                endpoint("/chat/completions", "POST", EndpointKind::Generation),
                endpoint("/embeddings", "POST", EndpointKind::Utility),
                endpoint("/rerank", "POST", EndpointKind::Utility),
                endpoint("/models", "GET", EndpointKind::Local),
            ],
        },
        RouteContract {
            downstream_protocol: DownstreamProtocol::Responses,
            public_prefix: "/ai/responses".to_string(),
            versions: vec!["unversioned".to_string(), "v1".to_string()],
            unversioned_alias_target: "current_v1_semantics".to_string(),
            endpoints: vec![
                endpoint("/responses", "POST", EndpointKind::Generation),
                endpoint("/models", "GET", EndpointKind::Local),
            ],
        },
        RouteContract {
            downstream_protocol: DownstreamProtocol::Anthropic,
            public_prefix: "/ai/anthropic".to_string(),
            versions: vec!["unversioned".to_string(), "v1".to_string()],
            unversioned_alias_target: "current_v1_semantics".to_string(),
            endpoints: vec![
                endpoint("/messages", "POST", EndpointKind::Generation),
                endpoint("/models", "GET", EndpointKind::Local),
            ],
        },
        RouteContract {
            downstream_protocol: DownstreamProtocol::Gemini,
            public_prefix: "/ai/gemini".to_string(),
            versions: vec![
                "unversioned".to_string(),
                "v1".to_string(),
                "v1beta".to_string(),
            ],
            unversioned_alias_target: "current_v1_semantics".to_string(),
            endpoints: vec![
                endpoint(
                    "/models/{model}:generateContent",
                    "POST",
                    EndpointKind::Generation,
                ),
                endpoint(
                    "/models/{model}:streamGenerateContent",
                    "POST",
                    EndpointKind::Generation,
                ),
                endpoint("/models/{model}:countTokens", "POST", EndpointKind::Utility),
                endpoint("/models", "GET", EndpointKind::Local),
            ],
        },
    ]
}

fn endpoint(path: &str, method: &str, kind: EndpointKind) -> RouteEndpoint {
    RouteEndpoint {
        path: path.to_string(),
        method: method.to_string(),
        kind,
    }
}

const REQUIRED_R72_EVIDENCE: [(&str, &str); 19] = [
    (
        "r7-2-usage-domain-registry",
        "domain::usage::fact::tests::registry_is_closed_stable_and_separates_rating_from_details",
    ),
    (
        "r7-2-openai-usage-producer",
        "transform::providers::openai::usage::tests::exact_usage_maps_mutually_exclusive_tokens_and_explicit_details",
    ),
    (
        "r7-2-responses-usage-producer",
        "transform::providers::responses::usage::tests::exact_top_level_and_nested_terminal_usage_map_without_double_counting",
    ),
    (
        "r7-2-anthropic-usage-producer",
        "transform::providers::anthropic::usage::tests::non_stream_preserves_four_mutually_exclusive_components_and_zero",
    ),
    (
        "r7-2-gemini-usage-producer",
        "transform::providers::gemini::usage::tests::strict_usage_maps_official_equation_and_complete_modality_details",
    ),
    (
        "r7-2-generation-usage-32-cells",
        "proxy::direct_execution_regression::generation_usage_fact_and_downstream_projection_matrix_covers_32_cells",
    ),
    (
        "r7-2-http-error-usage",
        "proxy::direct_execution_regression::anthropic_complete_http_error_body_retains_final_usage_for_all_downstreams",
    ),
    (
        "r7-2-stream-eof-usage",
        "proxy::direct_execution_regression::responses_stream_eof_without_terminal_fails_closed_for_all_downstreams",
    ),
    (
        "r7-2-client-cancel-usage",
        "proxy::direct_execution_regression::responses_stream_client_cancellation_closes_upstream_once_for_all_downstreams",
    ),
    (
        "r7-2-models-no-fact",
        "proxy::direct_execution_regression::request_record_models_list_routes_persist_one_targetless_success_for_every_alias",
    ),
    (
        "r7-2-embedding-usage",
        "proxy::direct_execution_regression::embeddings_execute_once_for_each_openai_wire_profile_and_preserve_the_response",
    ),
    (
        "r7-2-rerank-usage",
        "proxy::direct_execution_regression::compatible_rerank_is_a_single_call_transparent_transport_without_private_usage_parsing",
    ),
    (
        "r7-2-count-tokens-usage",
        "proxy::direct_execution_regression::r3_19_count_tokens_two_legal_shapes_use_gemini_and_vertex_once_without_usage",
    ),
    (
        "r7-2-evidence-v11",
        "service::request_evidence::envelope_tests::canonical_v11_usage_fact_presence_quantity_source_and_status_are_digest_sensitive",
    ),
    (
        "r7-2-diagnostic-v3",
        "domain::request_evidence::diagnostic::tests::kind_scope_and_detail_are_derived_as_one_sealed_mapping",
    ),
    (
        "r7-2-manager-usage-contract",
        "controller::request_record::tests::http_usage_fact_contract_and_known_lower_bound_filter_are_exact",
    ),
    (
        "r7-2-manager-openapi",
        "controller::request_record::tests::manager_request_record_openapi_covers_overview_diagnostics_and_artifact_contracts",
    ),
    (
        "r7-2-sqlite-migration",
        "crates/database/tests/r7_2_migration.rs::sqlite_r7_2_clean_and_populated_upgrade_are_equivalent_and_purge_business_rows",
    ),
    (
        "r7-2-postgres-migration",
        "crates/database/tests/r7_2_migration.rs::postgres_r7_2_clean_and_populated_upgrade_are_equivalent_and_purge_business_rows",
    ),
];
