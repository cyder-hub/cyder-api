fn parse_and_validate(source: &str) -> Result<CompatibilityMatrix, String> {
    let matrix = serde_yaml::from_str::<CompatibilityMatrix>(source)
        .map_err(|error| format!("parse source YAML: {error}"))?;
    validate_matrix(&matrix, &workspace_root()?)?;
    Ok(matrix)
}

fn validate_matrix(matrix: &CompatibilityMatrix, root: &Path) -> Result<(), String> {
    if matrix.schema_version != SCHEMA_VERSION || matrix.release != CURRENT_RELEASE {
        return Err(format!(
            "matrix must use schema {SCHEMA_VERSION} and release {CURRENT_RELEASE}"
        ));
    }
    if matrix.downstream_protocols != DownstreamProtocol::ALL
        || matrix.upstream_protocols != UpstreamProtocol::ALL
    {
        return Err("matrix must contain the exact four public and upstream wire protocols".into());
    }
    validate_product_boundary(&matrix.product_boundary)?;
    validate_channels(&matrix.channels)?;
    validate_routes(&matrix.routes)?;
    validate_generation_cells(&matrix.generation_cells)?;
    validate_images(&matrix.image_generation)?;
    validate_utilities(&matrix.utilities)?;
    validate_usage(&matrix.usage)?;
    validate_follow_up(&matrix.follow_up)?;
    validate_evidence(matrix, root)
}

fn validate_product_boundary(boundary: &ProductBoundary) -> Result<(), String> {
    let expected = ProductBoundary {
        administrator_model: "single_administrator_gateway".into(),
        max_business_dispatches: 1,
        evidence_schema: "V24".into(),
        usage_schema: "V2".into(),
        cost_schema: "request_record_data + request_record_tool".into(),
        settlement_schema: "wallet_settlement_status + credit_transaction".into(),
        artifact_schema: "request_artifact".into(),
        old_business_schema: "rejected".into(),
        evidence: vec![
            "r102-workspace-gate".into(),
            "r102-postgres-schema".into(),
            "r102-postgres-metered-image".into(),
            "r102-postgres-migration".into(),
            "r102-minio-object-store".into(),
            "r102-minio-artifact".into(),
            "r102-browser-tables".into(),
            "r102-browser-management".into(),
            "r10608-router-matrix".into(),
            "r10608-postgres-router".into(),
            "r10608-redis-catalog".into(),
            "r10608-migration-auth".into(),
            "r104r107-provider-lifecycle".into(),
            "r104r107-openrouter-policy".into(),
            "r104r107-zen-entry".into(),
            "r104r107-migration-auth".into(),
            "r104r107-migration-router".into(),
            "r104r107-portable-boundary".into(),
            "r104r107-browser-channel".into(),
            "r105r109-xai-conversation".into(),
            "r105r109-newapi-conversation".into(),
            "r105r109-provider-switch".into(),
            "r105r109-upgrade-auth".into(),
            "r105r109-diagnostics".into(),
            "r105r109-browser-channel".into(),
            "periodic-pricing-shared-route".into(),
            "phase2-v22-format".into(),
            "phase2-v22-rating".into(),
            "phase2-v5-pricing".into(),
            "phase2-browser-current".into(),
            "phase3-v23-format".into(),
            "phase3-v23-terminal".into(),
            "phase3-browser-current".into(),
            "v24-format".into(),
            "v24-rating".into(),
            "v24-migration".into(),
            "go-command-router".into(),
            "go-command-session".into(),
            "go-command-errors".into(),
            "go-command-billing".into(),
            "go-command-content".into(),
            "go-command-migration".into(),
            "go-command-diagnostics".into(),
            "go-command-directory".into(),

        ],
    };
    (boundary == &expected)
        .then_some(())
        .ok_or_else(|| format!("product boundary must pin the current {CURRENT_RELEASE} graph"))
}

fn validate_channels(channels: &[ChannelContract]) -> Result<(), String> {
    if channels.len() != ChannelType::ALL.len() {
        return Err(format!(
            "channels must contain exactly the {} current channel types",
            ChannelType::ALL.len()
        ));
    }
    let mut seen = HashSet::new();
    for channel in channels {
        if !seen.insert(channel.channel_type) {
            return Err(format!("duplicate channel {:?}", channel.channel_type));
        }
        let definition = channel.channel_type.definition();
        let expected = definition
            .apis
            .iter()
            .map(|api| ChannelApiContract {
                api_id: api.id,
                operations: api.implemented_operations().to_vec(),
                upstream_protocol: api.request_contract.wire_protocol(),
                supports_streaming: api.supports_streaming,
                default_conversation: api.is_default_generation,
            })
            .collect::<Vec<_>>();
        if channel.apis != expected {
            return Err(format!(
                "channel {:?} API list differs from the runtime registry; published={:?} runtime={:?}",
                channel.channel_type, channel.apis, expected
            ));
        }
    }
    if seen != ChannelType::ALL.into_iter().collect() {
        return Err("channel registry is incomplete".into());
    }
    Ok(())
}

fn validate_routes(routes: &[RouteContract]) -> Result<(), String> {
    let mut declared = BTreeSet::new();
    let mut addresses = BTreeSet::new();
    for group in routes {
        if group.versions.is_empty() || group.endpoints.is_empty() {
            return Err("route groups must have versions and endpoints".into());
        }
        for version in &group.versions {
            let version_prefix = match version.as_str() {
                "unversioned" => "",
                "v1" => "/v1",
                "v1beta" => "/v1beta",
                _ => return Err(format!("unknown public route version {version}")),
            };
            for endpoint in &group.endpoints {
                let key = RouteKey {
                    path: format!("{}{}{}", group.public_prefix, version_prefix, endpoint.path),
                    method: endpoint.method.clone(),
                    operation: endpoint.operation,
                    policy: endpoint.policy,
                    entry: group.entry,
                };
                if !addresses.insert((key.path.clone(), key.method.clone())) {
                    return Err(format!("duplicate public route {} {}", key.method, key.path));
                }
                declared.insert(key);
            }
        }
    }
    let expected = published_routes()
        .into_iter()
        .map(|route| RouteKey {
            path: format!("/ai{}", route.path),
            method: route.method.as_str().into(),
            operation: route_operation(route.operation),
            policy: route_policy(route.protocol_policy),
            entry: route_entry(route.entry),
        })
        .collect::<BTreeSet<_>>();
    if declared != expected || declared.len() != 66 {
        let missing = expected.difference(&declared).collect::<Vec<_>>();
        let extra = declared.difference(&expected).collect::<Vec<_>>();
        return Err(format!("public routes differ from runtime declaration; missing={missing:?} extra={extra:?}"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RouteKey {
    path: String,
    method: String,
    operation: RouteOperation,
    policy: RouteProtocolPolicy,
    entry: RouteEntry,
}

fn route_entry(entry: EntryKind) -> RouteEntry {
    match entry {
        EntryKind::Openai => RouteEntry::Openai,
        EntryKind::Anthropic => RouteEntry::Anthropic,
        EntryKind::Gemini => RouteEntry::Gemini,
        EntryKind::Aggregate => RouteEntry::Aggregate,
    }
}

fn route_policy(policy: ProtocolPolicy) -> RouteProtocolPolicy {
    match policy {
        ProtocolPolicy::Fixed(DownstreamProtocol::Openai) => RouteProtocolPolicy::Openai,
        ProtocolPolicy::Fixed(DownstreamProtocol::Responses) => RouteProtocolPolicy::Responses,
        ProtocolPolicy::Fixed(DownstreamProtocol::Anthropic) => RouteProtocolPolicy::Anthropic,
        ProtocolPolicy::Fixed(DownstreamProtocol::Gemini) => RouteProtocolPolicy::Gemini,
        ProtocolPolicy::AggregateModels => RouteProtocolPolicy::AggregateModels,
    }
}

fn route_operation(operation: PublishedOperation) -> RouteOperation {
    match operation {
        PublishedOperation::Business(RequestOperation::Conversation) => RouteOperation::Conversation,
        PublishedOperation::Business(RequestOperation::ImageGeneration) => RouteOperation::ImageGeneration,
        PublishedOperation::Business(RequestOperation::ImageEdit) => RouteOperation::ImageEdit,
        PublishedOperation::Business(RequestOperation::Embedding) => RouteOperation::Embedding,
        PublishedOperation::Business(RequestOperation::Rerank) => RouteOperation::Rerank,
        PublishedOperation::Business(RequestOperation::CountTokens) => RouteOperation::CountTokens,
        PublishedOperation::LocalModelsDirectory => RouteOperation::LocalModelsDirectory,
        PublishedOperation::LocalModelDetail => RouteOperation::LocalModelDetail,
    }
}

fn validate_generation_cells(cells: &[GenerationCell]) -> Result<(), String> {
    let expected_count = DownstreamProtocol::ALL.len() * UpstreamProtocol::ALL.len();
    if cells.len() != expected_count {
        return Err(format!("generation matrix must contain 4x4={expected_count} cells"));
    }
    let mut seen = HashSet::new();
    for cell in cells {
        if !seen.insert((cell.downstream, cell.upstream))
            || cell.non_stream != CellStatus::Verified
            || cell.stream != CellStatus::Verified
            || cell.evidence
                != [
                    "r102-transform-quality-gate".to_string(),
                    "r102-core-contracts".to_string(),
                    "r10608-router-matrix".to_string(),
                    "go-command-router".to_string(),
                ]
        {
            return Err("generation cells must be unique, verified, and use current evidence".into());
        }
    }
    for downstream in DownstreamProtocol::ALL {
        for upstream in UpstreamProtocol::ALL {
            if !seen.contains(&(downstream, upstream)) {
                return Err(format!("missing generation cell {downstream:?}->{upstream:?}"));
            }
        }
    }
    Ok(())
}

fn validate_images(images: &ImageGenerationContract) -> Result<(), String> {
    let expected_routes = published_paths_for(&[
        EndpointId::ImagesGenerations,
        EndpointId::ImagesEdits,
    ]);
    if images.public_routes != expected_routes
        || images.max_business_dispatches != 1
        || images.remote_image_fetch
        || images.channels.len() != ChannelType::ALL.len()
    {
        return Err(format!(
            "image contract must pin published routes, one dispatch, no fetch, and {} channels",
            ChannelType::ALL.len()
        ));
    }
    let expected = expected_image_channels();
    if images.channels != expected {
        return Err(format!(
            "image channel support/refusal matrix differs from {CURRENT_RELEASE}"
        ));
    }
    let mut aggregate = images
        .channels
        .iter()
        .flat_map(|cell| cell.evidence.iter().cloned())
        .collect::<BTreeSet<_>>();
    aggregate.extend([
        "r102-image-boundaries".into(),
        "r102-image-capacity".into(),
        "r102-artifact-degraded".into(),
        "r102-minio-object-store".into(),
        "r102-minio-artifact".into(),
    ]);
    if images.evidence.iter().cloned().collect::<BTreeSet<_>>() != aggregate {
        return Err("image aggregate evidence must equal the current cell and resource evidence".into());
    }
    Ok(())
}

fn expected_image_channels() -> Vec<ImageChannelContract> {
    use ChannelType as C;
    let cell = |channel_type, independent: &str, conversation: &str, streaming: &str, ids: &[&str]| ImageChannelContract {
        channel_type,
        independent_images: independent.into(),
        conversation_image_output: conversation.into(),
        streaming: streaming.into(),
        evidence: ids.iter().map(|value| (*value).into()).collect(),
    };
    vec![
        cell(C::Openai, "native_generation_and_edit", "responses_image_tool", "native_events", &["r102-native-generation", "r102-native-edit", "r102-native-aliases", "r102-logical-image-acl"]),
        cell(C::Anthropic, "rejected", "rejected", "not_applicable", &["r102-independent-image-reject"]),
        cell(C::Gemini, "gemini_bridge", "native_generate_content", "bridge_rejected", &["r102-gemini-bridge", "r102-gemini-stream-reject"]),
        cell(C::VertexAi, "gemini_bridge", "native_generate_content", "bridge_rejected", &["r102-vertex-bridge", "r102-gemini-stream-reject"]),
        cell(C::OpenaiCompatible, "native_generation_and_edit", "not_inferred", "native_events", &["r102-native-edit", "r102-native-aliases"]),
        cell(C::ResponsesCompatible, "rejected", "responses_image_tool", "not_applicable", &["r102-independent-image-reject"]),
        cell(C::AnthropicCompatible, "rejected", "rejected", "not_applicable", &["r102-independent-image-reject"]),
        cell(C::GeminiCompatible, "gemini_bridge", "native_generate_content", "bridge_rejected", &["r102-gemini-compatible-bridge", "r102-gemini-stream-reject"]),
        cell(C::Deepseek, "rejected", "rejected", "not_applicable", &["r102-independent-image-reject"]),
        cell(C::Clinepass, "rejected", "rejected", "not_applicable", &["r102-independent-image-reject"]),
        cell(C::Cliproxyapi, "native_generation_and_edit", "gemini_native_and_responses_image_tool", "native_and_conversation_events", &["r10608-cli-images", "r10608-cli-conversation-images"]),
        cell(C::Siliconflow, "siliconflow_url_generation_and_edit", "rejected", "synchronous_only", &["r10608-siliconflow-images"]),
        cell(C::Openrouter, "openrouter_json_generation_and_edit", "native_chat_image_output", "native_and_conversation_events", &["r104r107-openrouter-images", "r104r107-openrouter-image-formats", "r104r107-image-stream", "r104r107-buffered-json-stream", "r104r107-conversation-images"]),
        cell(C::OpencodeZen, "rejected", "not_inferred", "not_applicable", &["r104r107-zen-image-refusal", "r104r107-usage-ownership"]),
        cell(C::Xai, "xai_json_generation_and_edit", "responses_image_tool_local_binding", "conversation_events_only", &["r105r109-xai-images", "r105r109-xai-tool"]),
        cell(C::NewApi, "native_generation_and_edit", "chat_gemini_native_and_responses_image_tool", "images_and_conversation_events", &["r105r109-newapi-images", "r105r109-newapi-conversation-images"]),
        cell(C::OpencodeGo, "rejected", "not_inferred", "not_applicable", &["go-command-operations"]),
        cell(C::CommandCode, "rejected", "not_inferred", "not_applicable", &["go-command-operations"]),
    ]
}

fn validate_utilities(utilities: &[UtilityContract]) -> Result<(), String> {
    use DownstreamProtocol as D;
    use UpstreamProtocol as U;
    let expected = vec![
        UtilityContract { name: "models".into(), routes: published_paths_for(&[EndpointId::ModelsList, EndpointId::ModelsRetrieve]), method: "GET".into(), exposed_on: D::ALL.into(), allowed_upstreams: vec![], evidence: vec!["r102-utility-contracts".into()] },
        UtilityContract { name: "embeddings".into(), routes: published_paths_for(&[EndpointId::Embeddings]), method: "POST".into(), exposed_on: vec![D::Openai], allowed_upstreams: vec![U::Openai], evidence: vec!["r102-utility-contracts".into(), "r10608-siliconflow-embedding".into(), "r104r107-utility".into(), "r105r109-newapi-utility".into()] },
        UtilityContract { name: "rerank".into(), routes: published_paths_for(&[EndpointId::Rerank]), method: "POST".into(), exposed_on: vec![D::Openai], allowed_upstreams: vec![U::Openai], evidence: vec!["r102-utility-contracts".into(), "r10608-siliconflow-rerank".into(), "r104r107-utility".into(), "r104r107-rerank-unknown".into(), "r105r109-newapi-utility".into()] },
        UtilityContract { name: "countTokens".into(), routes: published_paths_for(&[EndpointId::GeminiCountTokens]), method: "POST".into(), exposed_on: vec![D::Gemini], allowed_upstreams: vec![U::Gemini], evidence: vec!["r102-utility-contracts".into()] },
    ];
    (utilities == expected)
        .then_some(())
        .ok_or_else(|| "utility contracts differ from the current router".into())
}

fn published_paths_for(ids: &[EndpointId]) -> Vec<String> {
    published_routes()
        .into_iter()
        .filter(|route| ids.contains(&route.endpoint_id))
        .map(|route| format!("/ai{}", route.path))
        .collect()
}

fn validate_usage(usage: &UsageContract) -> Result<(), String> {
    let dimensions = [
        "component_identity",
        "quantity_key",
        "quantity_value",
        "accounting_role",
        "image_result",
        "issue",
    ];
    if usage.schema_version != 2
        || usage.evidence_schema_version != 24
        || usage.storage != "request_record_data.billing_json + request_record_tool.billing_json"
        || usage
            .semantic_dimensions
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            != dimensions
        || usage.unknown_policy != "explicit_unknown_never_zero_fill"
        || usage.evidence
            != [
                "r102-usage-v2-domain".to_string(),
                "r102-rating-v4-domain".to_string(),
                "r102-evidence-v17-domain".to_string(),
                "r102-postgres-metered-image".to_string(),
                "r102-postgres-migration".to_string(),
                "r10608-billing".to_string(),
                "r104r107-billing".to_string(),
                "r104r107-usage-ownership".to_string(),
                "r104r107-platform-cost".to_string(),
                "r104r107-svg-flat".to_string(),
                "r105r109-billing".to_string(),
                "periodic-pricing-v18-domain".to_string(),
                "phase2-v22-format".to_string(),
                "phase2-v22-rating".to_string(),
                "phase2-v5-pricing".to_string(),
                "phase3-v23-format".to_string(),
                "phase3-v23-terminal".to_string(),
                "v24-format".to_string(),
                "v24-rating".to_string(),
                "go-command-billing".to_string(),
            ]
    {
        return Err("usage contract must pin Usage V2 keys, Evidence V24, saved primary/tool billing JSON, and explicit unknowns".into());
    }
    Ok(())
}

fn validate_follow_up(items: &[FollowUp]) -> Result<(), String> {
    let expected = ["R9.10", "R9.11", "R10.10", "operator"];
    if items.len() != expected.len()
        || items.iter().map(|item| item.owner.as_str()).collect::<Vec<_>>() != expected
        || items
            .iter()
            .any(|item| item.scope.is_empty() || item.reason.is_empty())
    {
        return Err("follow-up owners must remain the four explicit release boundaries".into());
    }
    Ok(())
}

fn validate_evidence(matrix: &CompatibilityMatrix, root: &Path) -> Result<(), String> {
    let mut by_id = BTreeMap::new();
    for item in &matrix.evidence {
        if item.id.is_empty()
            || item.reference.is_empty()
            || item.summary.is_empty()
            || by_id.insert(item.id.as_str(), item).is_some()
        {
            return Err("evidence IDs, references, and summaries must be non-empty and unique".into());
        }
        validate_evidence_reference(item, root)?;
    }
    let mut referenced = BTreeSet::new();
    referenced.extend(matrix.product_boundary.evidence.iter().map(String::as_str));
    for cell in &matrix.generation_cells {
        referenced.extend(cell.evidence.iter().map(String::as_str));
    }
    referenced.extend(matrix.image_generation.evidence.iter().map(String::as_str));
    for utility in &matrix.utilities {
        referenced.extend(utility.evidence.iter().map(String::as_str));
    }
    referenced.extend(matrix.usage.evidence.iter().map(String::as_str));
    let declared = by_id.keys().copied().collect::<BTreeSet<_>>();
    if referenced != declared {
        let missing = referenced.difference(&declared).copied().collect::<Vec<_>>();
        let orphan = declared.difference(&referenced).copied().collect::<Vec<_>>();
        return Err(format!(
            "evidence closure mismatch; missing={missing:?} orphan={orphan:?}"
        ));
    }
    Ok(())
}

fn validate_evidence_reference(item: &Evidence, root: &Path) -> Result<(), String> {
    match item.kind {
        EvidenceKind::Test => {
            let name = item
                .reference
                .rsplit("::")
                .next()
                .ok_or_else(|| format!("evidence '{}' has invalid test reference", item.id))?;
            let needle = format!("fn {name}(");
            let mut matches = Vec::new();
            collect_rust_test_symbols(root.join("crates"), &needle, &mut matches)?;
            collect_rust_test_symbols(root.join("server"), &needle, &mut matches)?;
            if matches.len() != 1 {
                return Err(format!(
                    "test evidence '{}' must resolve to exactly one current Rust test; found {} for {}",
                    item.id,
                    matches.len(),
                    item.reference
                ));
            }
        }
        EvidenceKind::Command => {
            const COMMANDS: [&str; 6] = [
                "rtk cargo test --locked --workspace",
                "rtk cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick",
                "rtk proxy python3 scripts/schema_contract_check.py --backend postgres",
                "rtk cargo test --locked -p cyder-object-store fixed_minio_object_store_conformance -- --ignored --nocapture",
                "rtk cargo test --locked -p cyder-api fixed_minio_artifact_end_to_end -- --ignored --nocapture",
                "rtk cargo test --locked -p cyder-api --lib direct_execution_regression",
            ];
            if !COMMANDS.contains(&item.reference.as_str()) {
                return Err(format!("command evidence '{}' is not allowlisted", item.id));
            }
        }
        EvidenceKind::Browser | EvidenceKind::Document => {
            let path = root.join(&item.reference);
            if !path.is_file() {
                return Err(format!(
                    "{} evidence '{}' does not resolve to {}",
                    item.kind.label(),
                    item.id,
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn collect_rust_test_symbols(
    path: PathBuf,
    needle: &str,
    matches: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if path.is_dir() {
        for entry in fs::read_dir(&path).map_err(|error| format!("read {}: {error}", path.display()))? {
            let entry = entry.map_err(|error| format!("read {}: {error}", path.display()))?;
            collect_rust_test_symbols(entry.path(), needle, matches)?;
        }
    } else if path.extension().is_some_and(|value| value == "rs") {
        let source = fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if source.contains(needle) {
            matches.push(path);
        }
    }
    Ok(())
}

fn verify_rendered(expected: &str, actual: &str) -> Result<(), String> {
    if expected == actual {
        Ok(())
    } else {
        Err(format!(
            "{} is stale; run compatibility_matrix --write",
            GENERATED_RELATIVE_PATH
        ))
    }
}
