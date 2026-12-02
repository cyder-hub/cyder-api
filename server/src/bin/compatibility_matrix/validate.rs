fn parse_and_validate(source: &str) -> Result<CompatibilityMatrix, String> {
    let matrix = serde_yaml::from_str::<CompatibilityMatrix>(source)
        .map_err(|error| format!("parse source YAML: {error}"))?;
    validate_matrix(&matrix, &workspace_root()?)?;
    Ok(matrix)
}

fn validate_matrix(matrix: &CompatibilityMatrix, root: &Path) -> Result<(), String> {
    if matrix.release != CURRENT_RELEASE {
        return Err(format!(
            "matrix must use release {CURRENT_RELEASE}"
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
        evidence_schema: "request_record + request_record_data + request_record_tool".into(),
        usage_schema: "native_owner_quantities".into(),
        cost_schema: "request_record_data + request_record_tool".into(),
        settlement_schema: "wallet_settlement_status + credit_transaction".into(),
        artifact_schema: "request_artifact".into(),
        database_installation: "fresh_database_only".into(),
        evidence: vec![
            "workspace-gate".into(),
            "postgres-schema".into(),
            "postgres-metered-image".into(),
            "native-postgres-bootstrap".into(),
            "minio-object-store".into(),
            "minio-artifact".into(),
            "native-browser-tables".into(),
            "native-browser-models".into(),
            "router-matrix".into(),
            "postgres-router".into(),
            "native-redis-catalog".into(),
            "native-user-authentication".into(),
            "provider-lifecycle".into(),
            "openrouter-policy".into(),
            "zen-entry".into(),
            "native-role-secret-rotation".into(),
            "native-key-group-dispatch".into(),
            "portable-boundary".into(),
            "native-browser-provider".into(),
            "xai-conversation".into(),
            "newapi-conversation".into(),
            "provider-switch".into(),
            "native-user-key-diagnostic-selection".into(),
            "diagnostics".into(),
            "native-browser-identity".into(),
            "periodic-pricing-shared-route".into(),
            "native-mixed-currency".into(),
            "native-fixed-unit-pricing".into(),
            "native-browser-pricing".into(),
            "native-owner-graph".into(),
            "native-browser-records".into(),
            "native-evidence-layout".into(),
            "native-independent-money".into(),
            "native-evidence-atomicity".into(),
            "go-command-router".into(),
            "go-command-session".into(),
            "go-command-errors".into(),
            "go-command-billing".into(),
            "go-command-content".into(),
            "go-command-native-configuration".into(),
            "go-command-diagnostics".into(),
            "go-command-directory".into(),
            "ollama-cloud-router".into(),
            "ollama-cloud-constraints".into(),
            "ollama-cloud-errors".into(),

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
        let expected_evidence = [
            "transform-quality-gate",
            "core-contracts",
            "router-matrix",
            "go-command-router",
        ]
        .into_iter()
        .chain((cell.upstream != UpstreamProtocol::Gemini).then_some("ollama-cloud-router"));
        if !seen.insert((cell.downstream, cell.upstream))
            || cell.non_stream != CellStatus::Verified
            || cell.stream != CellStatus::Verified
            || cell.evidence.iter().map(String::as_str).ne(expected_evidence)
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
        "image-boundaries".into(),
        "image-capacity".into(),
        "artifact-degraded".into(),
        "minio-object-store".into(),
        "minio-artifact".into(),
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
        cell(C::Openai, "native_generation_and_edit", "responses_image_tool", "native_events", &["native-generation", "native-edit", "native-aliases", "logical-image-acl"]),
        cell(C::Anthropic, "rejected", "rejected", "not_applicable", &["independent-image-reject"]),
        cell(C::Gemini, "gemini_bridge", "native_generate_content", "bridge_rejected", &["gemini-bridge", "gemini-stream-reject"]),
        cell(C::VertexAi, "gemini_bridge", "native_generate_content", "bridge_rejected", &["vertex-bridge", "gemini-stream-reject"]),
        cell(C::OpenaiCompatible, "native_generation_and_edit", "not_inferred", "native_events", &["native-edit", "native-aliases"]),
        cell(C::ResponsesCompatible, "rejected", "responses_image_tool", "not_applicable", &["independent-image-reject"]),
        cell(C::AnthropicCompatible, "rejected", "rejected", "not_applicable", &["independent-image-reject"]),
        cell(C::GeminiCompatible, "gemini_bridge", "native_generate_content", "bridge_rejected", &["gemini-compatible-bridge", "gemini-stream-reject"]),
        cell(C::Deepseek, "rejected", "rejected", "not_applicable", &["independent-image-reject"]),
        cell(C::Clinepass, "rejected", "rejected", "not_applicable", &["independent-image-reject"]),
        cell(C::Cliproxyapi, "native_generation_and_edit", "gemini_native_and_responses_image_tool", "native_and_conversation_events", &["cli-images", "cli-conversation-images"]),
        cell(C::Siliconflow, "siliconflow_url_generation_and_edit", "rejected", "synchronous_only", &["siliconflow-images"]),
        cell(C::Openrouter, "openrouter_json_generation_and_edit", "native_chat_image_output", "native_and_conversation_events", &["openrouter-images", "openrouter-image-formats", "image-stream", "buffered-json-stream", "conversation-images"]),
        cell(C::OpencodeZen, "rejected", "not_inferred", "not_applicable", &["zen-image-refusal", "usage-ownership"]),
        cell(C::Xai, "xai_json_generation_and_edit", "responses_image_tool_local_binding", "conversation_events_only", &["xai-images", "xai-tool"]),
        cell(C::NewApi, "native_generation_and_edit", "chat_gemini_native_and_responses_image_tool", "images_and_conversation_events", &["newapi-images", "newapi-conversation-images"]),
        cell(C::OpencodeGo, "rejected", "not_inferred", "not_applicable", &["go-command-operations"]),
        cell(C::CommandCode, "rejected", "not_inferred", "not_applicable", &["go-command-operations"]),
        cell(C::OllamaCloud, "rejected", "not_inferred", "not_applicable", &["ollama-cloud-operations"]),
    ]
}

fn validate_utilities(utilities: &[UtilityContract]) -> Result<(), String> {
    use DownstreamProtocol as D;
    use UpstreamProtocol as U;
    let expected = vec![
        UtilityContract { name: "models".into(), routes: published_paths_for(&[EndpointId::ModelsList, EndpointId::ModelsRetrieve]), method: "GET".into(), exposed_on: D::ALL.into(), allowed_upstreams: vec![], evidence: vec!["utility-contracts".into()] },
        UtilityContract { name: "embeddings".into(), routes: published_paths_for(&[EndpointId::Embeddings]), method: "POST".into(), exposed_on: vec![D::Openai], allowed_upstreams: vec![U::Openai], evidence: vec!["utility-contracts".into(), "siliconflow-embedding".into(), "utility".into(), "newapi-utility".into()] },
        UtilityContract { name: "rerank".into(), routes: published_paths_for(&[EndpointId::Rerank]), method: "POST".into(), exposed_on: vec![D::Openai], allowed_upstreams: vec![U::Openai], evidence: vec!["utility-contracts".into(), "siliconflow-rerank".into(), "utility".into(), "rerank-unknown".into(), "newapi-utility".into()] },
        UtilityContract { name: "countTokens".into(), routes: published_paths_for(&[EndpointId::GeminiCountTokens]), method: "POST".into(), exposed_on: vec![D::Gemini], allowed_upstreams: vec![U::Gemini], evidence: vec!["utility-contracts".into()] },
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
    if usage.storage != "request_record_data.billing_json + request_record_tool.billing_json"
        || usage
            .semantic_dimensions
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            != dimensions
        || usage.unknown_policy != "explicit_unknown_never_zero_fill"
        || usage.evidence
            != [
                "native-usage-observation".to_string(),
                "native-partial-rating".to_string(),
                "native-evidence-validation".to_string(),
                "postgres-metered-image".to_string(),
                "native-postgres-bootstrap".to_string(),
                "siliconflow-billing".to_string(),
                "openrouter-billing".to_string(),
                "usage-ownership".to_string(),
                "platform-cost".to_string(),
                "svg-flat".to_string(),
                "xai-newapi-billing".to_string(),
                "native-frozen-calendar".to_string(),
                "native-mixed-currency".to_string(),
                "native-fixed-unit-pricing".to_string(),
                "native-owner-graph".to_string(),
                "native-evidence-layout".to_string(),
                "native-independent-money".to_string(),
                "go-command-billing".to_string(),
            ]
    {
        return Err("usage contract must pin native owner quantities, saved primary/tool billing JSON, and explicit unknowns".into());
    }
    Ok(())
}

fn validate_follow_up(items: &[FollowUp]) -> Result<(), String> {
    let expected = ["operator"];
    if items.len() != expected.len()
        || items.iter().map(|item| item.owner.as_str()).collect::<Vec<_>>() != expected
        || items
            .iter()
            .any(|item| item.scope.is_empty() || item.reason.is_empty())
    {
        return Err("follow-up owners must remain the explicit operational boundary".into());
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
            const COMMANDS: [&str; 7] = [
                "cargo test --locked -p cyder-api --lib -- --exact service::auth::tests::totp_users::postgres_rotation_authenticates_all_roles --ignored --test-threads=1",
                "cargo test --locked --workspace",
                "cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick",
                "cargo test --locked -p cyder-database --features test-support -- --ignored --test-threads=1",
                "cargo test --locked -p cyder-object-store --features test-support --test contracts s3_ -- --ignored --test-threads=1",
                "cargo test --locked -p cyder-api --features test-support --test artifact_s3 -- --ignored --test-threads=1",
                "cargo test --locked -p cyder-api --lib direct_execution_regression",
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
