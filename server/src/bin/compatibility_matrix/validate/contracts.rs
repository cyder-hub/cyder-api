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
            "source_decode".to_string(),
            "unified_ir".to_string(),
            "target_encode".to_string(),
        ],
        cross_wire_failure_behavior: "fail_closed".to_string(),
        unknown_field_policy: UnknownFieldPolicy {
            ordinary_object_fields: "serde_default_silent_ignore".to_string(),
            unknown_tagged_semantics: "pre_send_explicit_reject".to_string(),
            registered_conflicts: "targeted_borrowed_value_check".to_string(),
            full_second_schema_audit: false,
            strict_target_profile_exception: "gemini_openai_recursive_closed_allowlist".to_string(),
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
        "proxy::error::response::tests::protocol_error_contracts_cover_all_112_proxy_and_8_router_combinations",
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

fn validate_upstream_source_contract(
    contract: &UpstreamSourceContract,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    const REQUIRED_EVIDENCE: [&str; 10] = [
        "r3-10-source-aggregate",
        "r3-10-source-repository",
        "r3-10-source-selector",
        "r3-10-manager-source-contract",
        "r3-10-runtime-source-contract",
        "r3-10-migration-contract",
        "r3-11-source-selector",
        "r3-11-model-source-config",
        "r3-11-source-impact-and-check",
        "r3-11-request-record-reason",
    ];
    const REQUIRED_R312_EVIDENCE: [&str; 3] = [
        "r3-12-request-patch-contract",
        "r3-12-request-patch-execution",
        "r3-12-request-patch-migration",
    ];
    if contract.owner != "R3.12"
        || contract.source_cardinality != "zero_to_many"
        || contract.source_identity != "source_id_only"
        || contract.aggregate_field != "upstream_sources"
        || contract.source_state != "explicit_enabled_and_default"
        || contract.default_semantics != "optional"
        || contract.profile_mutability != "create_only"
        || contract.family_uniqueness != "one_active_source_per_wire_family"
        || !contract.disabled_source_reserves_family
        || !contract.deleted_source_releases_family
        || contract.selection_order
            != [
                "protocol_match".to_string(),
                "inherit_all_provider_default_transform".to_string(),
                "explicit_model_default_transform".to_string(),
            ]
        || !contract.no_fallback_after_selection
        || contract.credential_scope != "provider"
        || contract.credential_representation != "opaque"
        || contract.model_scope != "model_source_selection_mode_and_visible_bindings"
        || contract.model_owner != "R3.11"
        || contract.request_patch_scope != "source_bound_variant"
        || contract.reasoning_scope != "protocol_transform_only"
        || contract.config_owner != "R3.12"
        || contract.evidence.len() != REQUIRED_EVIDENCE.len() + REQUIRED_R312_EVIDENCE.len()
        || contract.evidence[..REQUIRED_EVIDENCE.len()] != REQUIRED_EVIDENCE
        || contract.evidence[REQUIRED_EVIDENCE.len()..] != REQUIRED_R312_EVIDENCE
    {
        return Err(
            "upstream_source_contract must pin the R3.12 Source-bound Variant scope while preserving the R3.10 zero-to-many Source and R3.11 model-scoped selector boundary"
                .to_string(),
        );
    }
    for id in REQUIRED_EVIDENCE {
        if !evidence.contains_key(id) {
            return Err(format!("upstream_source_contract requires evidence '{id}'"));
        }
    }
    Ok(())
}

fn validate_upstream_source_profiles(
    profiles: &[UpstreamSourceProfileContract],
) -> Result<(), String> {
    if profiles.len() != UpstreamProfileType::ALL.len() {
        return Err(format!(
            "upstream_source_profiles must contain {} entries, found {}",
            UpstreamProfileType::ALL.len(),
            profiles.len()
        ));
    }
    let mut seen = HashSet::new();
    for profile in profiles {
        if !seen.insert(profile.profile_type) {
            return Err(format!(
                "duplicate upstream Source profile for {:?}",
                profile.profile_type
            ));
        }
        let runtime = upstream_runtime_profile(&profile.profile_type);
        if profile.upstream_protocol != runtime.upstream_protocol
            || profile.dialect != runtime.dialect.as_key()
            || profile.auth != runtime.auth.as_key()
            || profile.endpoint != runtime.endpoint.as_key()
        {
            return Err(format!(
                "upstream Source profile for {:?} differs from upstream_runtime_profile",
                profile.profile_type
            ));
        }
    }
    if seen != UpstreamProfileType::ALL.into_iter().collect() {
        return Err("upstream_source_profiles do not exhaust UpstreamProfileType::ALL".to_string());
    }
    Ok(())
}

fn validate_openai_wire_profiles(
    profiles: &[OpenAiWireProfileContract],
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    let expected = expected_openai_wire_profiles();
    if profiles != expected {
        return Err(
            "openai_wire_profiles must exactly pin OPENAI, OPENAI_COMPATIBLE, and GEMINI_OPENAI Base URL, auth, operation availability/defaults, and field policies"
                .to_string(),
        );
    }
    for profile in profiles {
        for id in &profile.evidence {
            let item = evidence.get(id.as_str()).ok_or_else(|| {
                format!(
                    "OpenAI-wire Profile {:?} references unknown evidence '{id}'",
                    profile.profile_type
                )
            })?;
            if item.kind != EvidenceKind::Test {
                return Err(format!(
                    "OpenAI-wire Profile {:?} evidence '{id}' must be an executable test",
                    profile.profile_type
                ));
            }
        }
    }
    Ok(())
}

fn expected_openai_wire_profiles() -> Vec<OpenAiWireProfileContract> {
    vec![
        OpenAiWireProfileContract {
            profile_type: UpstreamProfileType::Openai,
            base_url_requirement: BaseUrlRequirement::OptionalWithDefault,
            default_base_url: Some("https://api.openai.com/v1".to_string()),
            base_url_customizable: true,
            auth: "bearer_api_key".to_string(),
            chat: openai_wire_operation(
                OperationAvailability::Configurable,
                true,
                "official_fields_validated_unknown_extensions_passthrough",
            ),
            embeddings: openai_wire_operation(
                OperationAvailability::Configurable,
                true,
                "official_fields_validated_unknown_extensions_passthrough",
            ),
            rerank: openai_wire_operation(OperationAvailability::Unsupported, false, "unsupported"),
            evidence: vec![
                "r3-16-profile-field-policy".to_string(),
                "r3-16-profile-source-contract".to_string(),
                "r3-16-embeddings-direct".to_string(),
                "r3-16-rerank-profile-guard".to_string(),
            ],
        },
        OpenAiWireProfileContract {
            profile_type: UpstreamProfileType::OpenaiCompatible,
            base_url_requirement: BaseUrlRequirement::Required,
            default_base_url: None,
            base_url_customizable: true,
            auth: "bearer_api_key".to_string(),
            chat: openai_wire_operation(
                OperationAvailability::Configurable,
                true,
                "core_fields_validated_vendor_extensions_passthrough",
            ),
            embeddings: openai_wire_operation(
                OperationAvailability::Configurable,
                false,
                "core_fields_validated_vendor_extensions_passthrough",
            ),
            rerank: openai_wire_operation(
                OperationAvailability::Configurable,
                false,
                "opaque_envelope_passthrough",
            ),
            evidence: vec![
                "r3-16-profile-field-policy".to_string(),
                "r3-16-profile-source-contract".to_string(),
                "r3-16-embeddings-direct".to_string(),
                "r3-16-rerank-direct".to_string(),
                "r3-20-openai-compatible-chat".to_string(),
                "r3-20-openai-compatible-stream".to_string(),
                "r3-20-openai-compatible-embeddings".to_string(),
            ],
        },
        OpenAiWireProfileContract {
            profile_type: UpstreamProfileType::GeminiOpenai,
            base_url_requirement: BaseUrlRequirement::OptionalWithDefault,
            default_base_url: Some(
                "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
            ),
            base_url_customizable: true,
            auth: "bearer_api_key".to_string(),
            chat: openai_wire_operation(
                OperationAvailability::Configurable,
                true,
                "recursive_closed_allowlist",
            ),
            embeddings: openai_wire_operation(
                OperationAvailability::Configurable,
                true,
                "model_input_closed_contract",
            ),
            rerank: openai_wire_operation(OperationAvailability::Unsupported, false, "unsupported"),
            evidence: vec![
                "r3-16-profile-field-policy".to_string(),
                "r3-16-profile-source-contract".to_string(),
                "r3-16-gemini-openai-closed-policy".to_string(),
                "r3-16-embeddings-direct".to_string(),
                "r3-16-rerank-profile-guard".to_string(),
            ],
        },
    ]
}

fn openai_wire_operation(
    availability: OperationAvailability,
    default_enabled: bool,
    field_policy: &str,
) -> OpenAiWireOperationContract {
    OpenAiWireOperationContract {
        availability,
        default_enabled,
        field_policy: field_policy.to_string(),
    }
}

fn validate_gemini_wire_contract(
    contract: &GeminiWireContract,
    evidence: &HashMap<&str, &Evidence>,
) -> Result<(), String> {
    if contract != &expected_gemini_wire_contract() {
        return Err(
            "gemini_wire_contract must exactly pin GEMINI/VERTEX profiles, model operations, downstream surface, prohibited products, local Models, and Gemini-only countTokens"
                .to_string(),
        );
    }
    for id in &contract.evidence {
        let item = evidence
            .get(id.as_str())
            .ok_or_else(|| format!("Gemini-wire contract references unknown evidence '{id}'"))?;
        if item.kind != EvidenceKind::Test {
            return Err(format!(
                "Gemini-wire contract evidence '{id}' must be an executable test"
            ));
        }
    }
    Ok(())
}

fn expected_gemini_wire_contract() -> GeminiWireContract {
    GeminiWireContract {
        profiles: vec![
            GeminiWireProfileContract {
                profile_type: UpstreamProfileType::Gemini,
                auth: "x_goog_api_key".to_string(),
                endpoint: "normalized_model_collection".to_string(),
            },
            GeminiWireProfileContract {
                profile_type: UpstreamProfileType::Vertex,
                auth: "oauth_bearer".to_string(),
                endpoint: "vertex_publisher_model_collection".to_string(),
            },
        ],
        operations: vec![
            GeminiWireOperationContract {
                action: "generate_content".to_string(),
                suffix: ":generateContent".to_string(),
                query: None,
            },
            GeminiWireOperationContract {
                action: "stream_generate_content".to_string(),
                suffix: ":streamGenerateContent".to_string(),
                query: Some("alt=sse".to_string()),
            },
            GeminiWireOperationContract {
                action: "count_tokens".to_string(),
                suffix: ":countTokens".to_string(),
                query: None,
            },
        ],
        downstream_surface: GeminiDownstreamSurfaceContract {
            exposed: vec![
                "models".to_string(),
                "generate_content".to_string(),
                "stream_generate_content".to_string(),
                "count_tokens".to_string(),
            ],
            prohibited: vec![
                "interactions".to_string(),
                "live".to_string(),
                "batch".to_string(),
                "files".to_string(),
                "caching".to_string(),
                "embeddings".to_string(),
                "media_generation".to_string(),
                "remote_model_discovery".to_string(),
            ],
            models_execution: "local_catalog".to_string(),
            count_tokens_allowed_upstreams: vec![UpstreamProtocol::Gemini],
        },
        evidence: vec![
            "r3-19-profile-equivalence".to_string(),
            "r3-19-profile-registry".to_string(),
            "r3-19-source-check".to_string(),
            "r3-19-route-boundary".to_string(),
            "r3-19-count-tokens".to_string(),
            "r3-19-count-tokens-reject".to_string(),
        ],
    }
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
