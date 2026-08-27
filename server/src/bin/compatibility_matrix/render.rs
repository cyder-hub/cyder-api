fn render_markdown(matrix: &CompatibilityMatrix) -> String {
    let mut output = String::new();
    writeln!(
        output,
        "<!-- GENERATED FILE. DO NOT EDIT. Canonical source: `{SOURCE_RELATIVE_PATH}`. -->"
    )
    .unwrap();
    writeln!(output, "# Protocol Compatibility\n").unwrap();
    writeln!(
        output,
        "This document reports current, evidence-backed runtime behavior. It is generated deterministically by `cargo run -p cyder-api --bin compatibility_matrix -- --write` from `{SOURCE_RELATIVE_PATH}`."
    )
    .unwrap();
    writeln!(
        output,
        "\nUnversioned downstream routes are compatibility aliases for the current `/v1` semantics. They are not a protocol-version claim; a future `/v2` may become the alias target without removing the unversioned route."
    )
    .unwrap();

    writeln!(output, "\n## Protocol boundaries\n").unwrap();
    writeln!(output, "- Matrix schema: v{}", matrix.schema_version).unwrap();
    writeln!(
        output,
        "- Downstream: {}",
        join_downstream(&matrix.downstream_protocols)
    )
    .unwrap();
    writeln!(
        output,
        "- Upstream: {}",
        join_upstream(&matrix.upstream_protocols)
    )
    .unwrap();

    let error_contracts = &matrix.downstream_error_contracts;
    writeln!(output, "\n## Downstream error contracts\n").unwrap();
    writeln!(
        output,
        "- Scope: HTTP error envelopes apply before response headers are committed: `{}`.",
        error_contracts.scope.before_headers_committed
    )
    .unwrap();
    writeln!(
        output,
        "- After headers are committed, stream/error ownership remains with {}.",
        error_contracts
            .scope
            .after_headers_committed_owners
            .join(", ")
    )
    .unwrap();
    writeln!(
        output,
        "- Provider error extension location: `{}`.",
        extension_location_label(error_contracts.scope.upstream_error_location)
    )
    .unwrap();
    writeln!(
        output,
        "- Every pre-commit error is JSON with `X-Request-ID`, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`; Anthropic also returns `request-id`."
    )
    .unwrap();
    writeln!(
        output,
        "- OpenAI, Responses, and Anthropic 401 responses use `WWW-Authenticate: Bearer`; Gemini does not. `Retry-After` appears only when an exact producer fact exists."
    )
    .unwrap();

    writeln!(output, "\n### Protocol envelopes\n").unwrap();
    writeln!(
        output,
        "| Protocol | Envelope | Stable code path | Request ID body path | Request ID headers | Upstream error path | Evidence |"
    )
    .unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- | --- | --- |").unwrap();
    for contract in &error_contracts.protocols {
        writeln!(
            output,
            "| {} | `{}` | `{}` | `{}` | {} | `{}` | {} |",
            downstream_label(contract.downstream_protocol),
            error_envelope_label(contract.envelope),
            contract.stable_code_path,
            contract.request_id_body_path,
            contract
                .request_id_headers
                .iter()
                .map(|header| format!("`{header}`"))
                .collect::<Vec<_>>()
                .join(", "),
            contract.upstream_error_path,
            contract.evidence.join(", ")
        )
        .unwrap();
    }

    writeln!(output, "\n### Router rejections\n").unwrap();
    writeln!(output, "| Stable code | HTTP status | Required header |").unwrap();
    writeln!(output, "| --- | --- | --- |").unwrap();
    for rejection in &error_contracts.router_rejections {
        writeln!(
            output,
            "| `{}` | {} | {} |",
            rejection.code,
            rejection.http_status,
            rejection.required_header.as_deref().unwrap_or("—")
        )
        .unwrap();
    }

    let transform_contract = &matrix.transform_runtime_contract;
    writeln!(output, "\n## Transform runtime contract\n").unwrap();
    writeln!(
        output,
        "- Owner: `{}`. Same-wire behavior is `{}`; observation failure is `{}`.",
        transform_contract.owner,
        transform_contract.same_wire_behavior,
        transform_contract.same_wire_observation_failure
    )
    .unwrap();
    writeln!(
        output,
        "- Cross-wire pipeline: `{}`; any pipeline failure is `{}`.",
        transform_contract.cross_wire_pipeline.join(" -> "),
        transform_contract.cross_wire_failure_behavior
    )
    .unwrap();
    writeln!(
        output,
        "- Unknown-field policy: ordinary object fields `{}`; unknown tagged semantics `{}`; registered conflicts `{}`; full second schema audit `{}`; strict target exception `{}`.",
        transform_contract
            .unknown_field_policy
            .ordinary_object_fields,
        transform_contract
            .unknown_field_policy
            .unknown_tagged_semantics,
        transform_contract.unknown_field_policy.registered_conflicts,
        transform_contract
            .unknown_field_policy
            .full_second_schema_audit,
        transform_contract
            .unknown_field_policy
            .strict_target_profile_exception
    )
    .unwrap();
    writeln!(
        output,
        "- Loss policy: minor `{}`, major `{}`, deterministic text downgrade `{}`.",
        transform_contract.loss_policy.minor,
        transform_contract.loss_policy.major,
        transform_contract.loss_policy.deterministic_text_downgrade
    )
    .unwrap();
    writeln!(
        output,
        "- Header boundary: before commit `{}`; after commit `{}`; normal terminal after failure `{}`.",
        transform_contract.header_boundary.before_commit,
        transform_contract.header_boundary.after_commit,
        transform_contract
            .header_boundary
            .normal_terminal_after_failure
    )
    .unwrap();
    writeln!(
        output,
        "- Diagnostics: visibility `{}`, retained fact cap `{}`, overflow accounted `{}`, payload-free `{}`, public extensions `{}`.",
        transform_contract.diagnostics.visibility,
        transform_contract.diagnostics.max_retained_facts,
        transform_contract.diagnostics.overflow_accounted,
        transform_contract.diagnostics.payload_free,
        transform_contract.diagnostics.public_extensions
    )
    .unwrap();
    writeln!(
        output,
        "- Transform diagnostics persistence enabled: `{}`; persistence owner `{}`; final matrix owner `{}`.",
        transform_contract.persistence.enabled,
        transform_contract.persistence.owner,
        transform_contract.final_matrix_owner
    )
    .unwrap();
    writeln!(output, "\n### Advanced cell owners\n").unwrap();
    writeln!(output, "| Upstream protocol | Owner |").unwrap();
    writeln!(output, "| --- | --- |").unwrap();
    for owner in &transform_contract.advanced_cell_owners {
        writeln!(
            output,
            "| {} | `{}` |",
            upstream_label(owner.upstream_protocol),
            owner.owner
        )
        .unwrap();
    }
    writeln!(
        output,
        "\nEvidence: {}.",
        transform_contract.evidence.join(", ")
    )
    .unwrap();

    let source_contract = &matrix.upstream_source_contract;
    writeln!(output, "\n## Upstream Source contract\n").unwrap();
    writeln!(
        output,
        "- Owner: `{}`; aggregate field `{}` has `{}` cardinality and `{}` identity. Source state is `{}`, default semantics are `{}`, and Profile mutability is `{}`.",
        source_contract.owner,
        source_contract.aggregate_field,
        source_contract.source_cardinality,
        source_contract.source_identity,
        source_contract.source_state,
        source_contract.default_semantics,
        source_contract.profile_mutability
    )
    .unwrap();
    writeln!(
        output,
        "- Family uniqueness is `{}`; disabled Sources reserve family capacity: `{}`; deleted Sources release it: `{}`.",
        source_contract.family_uniqueness,
        source_contract.disabled_source_reserves_family,
        source_contract.deleted_source_releases_family
    )
    .unwrap();
    writeln!(
        output,
        "- Selection order: `{}`; no fallback after selection: `{}`. Credentials remain `{}` scoped and `{}` representation; models use `{}`.",
        source_contract.selection_order.join(" -> "),
        source_contract.no_fallback_after_selection,
        source_contract.credential_scope,
        source_contract.credential_representation,
        source_contract.model_scope
    )
    .unwrap();
    writeln!(
        output,
        "- Model owner: `{}`; Request Patch scope: `{}`; Reasoning scope: `{}`; configuration owner: `{}`.",
        source_contract.model_owner,
        source_contract.request_patch_scope,
        source_contract.reasoning_scope,
        source_contract.config_owner
    )
    .unwrap();
    writeln!(
        output,
        "- Evidence: {}.",
        source_contract.evidence.join(", ")
    )
    .unwrap();

    writeln!(output, "\n## Upstream Source profiles\n").unwrap();
    writeln!(
        output,
        "| Profile type | Upstream protocol | Dialect | Auth | Endpoint |"
    )
    .unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- |").unwrap();
    for profile in &matrix.upstream_source_profiles {
        writeln!(
            output,
            "| {} | {} | `{}` | `{}` | `{}` |",
            profile_label(profile.profile_type),
            upstream_label(profile.upstream_protocol),
            profile.dialect,
            profile.auth,
            profile.endpoint
        )
        .unwrap();
    }

    writeln!(output, "\n## OpenAI-wire Profile contracts\n").unwrap();
    writeln!(
        output,
        "| Profile | Base URL requirement | Default Base URL | Customizable | Auth | Chat | Chat field policy | Embeddings | Embeddings field policy | Rerank | Rerank field policy | Evidence |"
    )
    .unwrap();
    writeln!(
        output,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    )
    .unwrap();
    for profile in &matrix.openai_wire_profiles {
        writeln!(
            output,
            "| {} | `{}` | {} | `{}` | `{}` | {} | `{}` | {} | `{}` | {} | `{}` | {} |",
            profile_label(profile.profile_type),
            profile.base_url_requirement.label(),
            profile.default_base_url.as_deref().unwrap_or("—"),
            profile.base_url_customizable,
            profile.auth,
            operation_contract_label(&profile.chat),
            profile.chat.field_policy,
            operation_contract_label(&profile.embeddings),
            profile.embeddings.field_policy,
            operation_contract_label(&profile.rerank),
            profile.rerank.field_policy,
            profile.evidence.join(", ")
        )
        .unwrap();
    }

    let gemini_contract = &matrix.gemini_wire_contract;
    writeln!(output, "\n## Gemini-wire Profile and surface contract\n").unwrap();
    writeln!(
        output,
        "| Profile | Auth | Model collection |\n| --- | --- | --- |"
    )
    .unwrap();
    for profile in &gemini_contract.profiles {
        writeln!(
            output,
            "| {} | `{}` | `{}` |",
            profile_label(profile.profile_type),
            profile.auth,
            profile.endpoint
        )
        .unwrap();
    }
    writeln!(output, "\n### Model operations\n").unwrap();
    writeln!(output, "| Action | Suffix | Query |\n| --- | --- | --- |").unwrap();
    for operation in &gemini_contract.operations {
        writeln!(
            output,
            "| `{}` | `{}` | `{}` |",
            operation.action,
            operation.suffix,
            operation.query.as_deref().unwrap_or("—")
        )
        .unwrap();
    }
    writeln!(
        output,
        "\n- Exposed Gemini downstream surface: {}.",
        gemini_contract.downstream_surface.exposed.join(", ")
    )
    .unwrap();
    writeln!(
        output,
        "- Prohibited Gemini downstream products: {}.",
        gemini_contract.downstream_surface.prohibited.join(", ")
    )
    .unwrap();
    writeln!(
        output,
        "- Models execution: `{}`; countTokens allowed upstreams: {}.",
        gemini_contract.downstream_surface.models_execution,
        join_upstream(
            &gemini_contract
                .downstream_surface
                .count_tokens_allowed_upstreams
        )
    )
    .unwrap();
    writeln!(
        output,
        "- Evidence: {}.",
        gemini_contract.evidence.join(", ")
    )
    .unwrap();

    let usage_contract = &matrix.usage_fact_contract;
    writeln!(output, "\n## UsageFact contract\n").unwrap();
    writeln!(
        output,
        "- Owner `{}`; UsageFact schema v{}; Evidence V{}; Diagnostic V{}.",
        usage_contract.owner,
        usage_contract.schema_version,
        usage_contract.evidence_schema_version,
        usage_contract.diagnostic_schema_version,
    )
    .unwrap();
    writeln!(
        output,
        "- Storage `{}`; fact source `{}`; downstream usage projection is a separate compatibility surface.",
        usage_contract.storage, usage_contract.fact_source,
    )
    .unwrap();
    writeln!(
        output,
        "- Lifecycle: dispatch `{}`; no dispatch `{}`; complete response `{}`; complete HTTP error `{}`; abnormal EOF `{}`; client cancel `{}`.",
        usage_contract.lifecycle.dispatch,
        usage_contract.lifecycle.no_dispatch,
        usage_contract.lifecycle.complete_response,
        usage_contract.lifecycle.complete_http_error,
        usage_contract.lifecycle.abnormal_eof,
        usage_contract.lifecycle.client_cancel,
    )
    .unwrap();
    writeln!(
        output,
        "- Lifecycle evidence: {}.",
        usage_contract.lifecycle.evidence.join(", ")
    )
    .unwrap();
    writeln!(output, "\n### Closed Usage registry\n").unwrap();
    writeln!(
        output,
        "| Field | Kind | Applicable producer profiles | Evidence |\n| --- | --- | --- | --- |"
    )
    .unwrap();
    for field in &usage_contract.fields {
        writeln!(
            output,
            "| `{}` | `{}` | {} | {} |",
            field.key,
            usage_field_kind_label(field.kind),
            join_usage_profiles(&field.producers),
            field.evidence.join(", "),
        )
        .unwrap();
    }
    writeln!(
        output,
        "\nContract evidence: {}.",
        usage_contract.evidence.join(", ")
    )
    .unwrap();

    writeln!(output, "\n## Public downstream routes\n").unwrap();
    writeln!(
        output,
        "| Protocol | Prefix | Versions | Endpoint | Method | Kind |"
    )
    .unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- | --- |").unwrap();
    for route in &matrix.routes {
        for endpoint in &route.endpoints {
            writeln!(
                output,
                "| {} | `{}` | {} | `{}` | {} | {} |",
                downstream_label(route.downstream_protocol),
                route.public_prefix,
                route.versions.join(", "),
                endpoint.path,
                endpoint.method,
                endpoint_kind_label(endpoint.kind)
            )
            .unwrap();
        }
    }

    writeln!(output, "\n## Generation base dimensions\n").unwrap();
    writeln!(
        output,
        "| Downstream | Upstream | Non-stream text | Stream text | Usage | Normal termination | Upstream error | Cancellation | Owner | Evidence |"
    )
    .unwrap();
    writeln!(
        output,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    )
    .unwrap();
    for cell in &matrix.generation_cells {
        let owners = cell
            .base
            .entries()
            .into_iter()
            .filter_map(|(_, assessment)| assessment.owner.as_deref())
            .collect::<HashSet<_>>();
        let evidence_ids = cell
            .base
            .entries()
            .into_iter()
            .flat_map(|(_, assessment)| assessment.evidence.iter().map(String::as_str))
            .collect::<HashSet<_>>();
        writeln!(
            output,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            downstream_label(cell.downstream),
            upstream_label(cell.upstream),
            cell.base.non_stream_text.status.label(),
            cell.base.stream_text.status.label(),
            cell.base.usage.status.label(),
            cell.base.normal_termination.status.label(),
            cell.base.upstream_error.status.label(),
            cell.base.cancellation.status.label(),
            sorted_join(owners),
            sorted_join(evidence_ids)
        )
        .unwrap();
    }

    writeln!(output, "\n## Generation UsageFact matrix\n").unwrap();
    writeln!(
        output,
        "| Downstream | Upstream | Mode | Producer profile | UsageFact | Downstream usage projection | Evidence |"
    )
    .unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- | --- | --- |").unwrap();
    for cell in &matrix.generation_usage_cells {
        writeln!(
            output,
            "| {} | {} | `{}` | `{}` | {} | `{}` | {} |",
            downstream_label(cell.downstream),
            upstream_label(cell.upstream),
            cell.mode.label(),
            cell.producer_profile,
            cell.usage_fact.label(),
            cell.downstream_projection.label(),
            cell.evidence.join(", "),
        )
        .unwrap();
    }

    writeln!(output, "\n## Generation advanced dimensions\n").unwrap();
    writeln!(
        output,
        "| Downstream | Upstream | Tools | Reasoning | Multimodal | Structured output | Owner | Evidence |"
    )
    .unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- | --- | --- | --- |").unwrap();
    for cell in &matrix.generation_cells {
        let owners = cell
            .advanced
            .entries()
            .into_iter()
            .filter_map(|(_, assessment)| assessment.owner.as_deref())
            .collect::<HashSet<_>>();
        let evidence_ids = cell
            .advanced
            .entries()
            .into_iter()
            .flat_map(|(_, assessment)| assessment.evidence.iter().map(String::as_str))
            .collect::<HashSet<_>>();
        writeln!(
            output,
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            downstream_label(cell.downstream),
            upstream_label(cell.upstream),
            cell.advanced.tools.status.label(),
            cell.advanced.reasoning.status.label(),
            cell.advanced.multimodal.status.label(),
            cell.advanced.structured_output.status.label(),
            sorted_join(owners),
            sorted_join(evidence_ids)
        )
        .unwrap();
    }

    writeln!(output, "\n## Utility contracts\n").unwrap();
    writeln!(
        output,
        "| Utility | Route suffix | Method | Exposed on | Not exposed on | Execution | Allowed upstreams | Incompatible upstream | UsageFact | Verification | Owner | Evidence |"
    )
    .unwrap();
    writeln!(
        output,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    )
    .unwrap();
    for utility in &matrix.utilities {
        writeln!(
            output,
            "| {} | `{}` | {} | {} | {} | {} | {} | {} | `{}` | {} | {} | {} |",
            utility.name,
            utility.route_suffix,
            utility.method,
            join_downstream(&utility.exposed_on),
            join_downstream(&utility.not_exposed_on),
            utility_execution_label(utility.execution),
            join_upstream(&utility.allowed_upstreams),
            incompatible_behavior_label(utility.incompatible_upstream_behavior),
            utility.usage_fact_behavior.label(),
            utility.verification.status.label(),
            utility.verification.owner.as_deref().unwrap_or("—"),
            utility.verification.evidence.join(", ")
        )
        .unwrap();
    }

    writeln!(output, "\n## Evidence registry\n").unwrap();
    writeln!(output, "| ID | Kind | Reference | Summary |").unwrap();
    writeln!(output, "| --- | --- | --- | --- |").unwrap();
    for item in &matrix.evidence {
        writeln!(
            output,
            "| `{}` | {} | `{}` | {} |",
            item.id,
            evidence_kind_label(item.kind),
            item.reference.replace('|', "\\|"),
            item.summary.replace('|', "\\|")
        )
        .unwrap();
    }

    writeln!(output, "\n## Status semantics\n").unwrap();
    writeln!(
        output,
        "- Base: `verified`, `partial`, `unavailable`, `not_verified`."
    )
    .unwrap();
    writeln!(
        output,
        "- Advanced: `full`, `controlled_loss`, `explicit_reject`, `not_verified`."
    )
    .unwrap();
    writeln!(
        output,
        "- Usage projection: `native_preserved` retains same-wire syntax, `present_exact` emits only exactly representable cross-wire fields, and `omitted_inexact` deliberately emits no usage object."
    )
    .unwrap();
    writeln!(
        output,
        "- UsageFact is upstream-wire evidence and is never reconstructed from a downstream projection."
    )
    .unwrap();
    writeln!(
        output,
        "- `verified` requires direct execution through routing, materialization, transport, downstream output, and call-count assertions. Transform-only evidence is insufficient."
    )
    .unwrap();
    output
}

fn sorted_join(values: HashSet<&str>) -> String {
    if values.is_empty() {
        return "—".to_string();
    }
    let mut values = values.into_iter().collect::<Vec<_>>();
    values.sort_unstable();
    values.join(", ")
}

fn join_downstream(values: &[DownstreamProtocol]) -> String {
    if values.is_empty() {
        return "—".to_string();
    }
    values
        .iter()
        .map(|value| downstream_label(*value))
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_upstream(values: &[UpstreamProtocol]) -> String {
    if values.is_empty() {
        return "—".to_string();
    }
    values
        .iter()
        .map(|value| upstream_label(*value))
        .collect::<Vec<_>>()
        .join(", ")
}

fn join_usage_profiles(values: &[UsageProducerProfile]) -> String {
    if values.is_empty() {
        return "—".to_string();
    }
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

const fn usage_field_kind_label(value: UsageFieldKind) -> &'static str {
    match value {
        UsageFieldKind::RatingMeter => "rating_meter",
        UsageFieldKind::NonAdditiveDetail => "non_additive_detail",
    }
}

const fn downstream_label(value: DownstreamProtocol) -> &'static str {
    match value {
        DownstreamProtocol::Openai => "OpenAI",
        DownstreamProtocol::Responses => "Responses",
        DownstreamProtocol::Anthropic => "Anthropic",
        DownstreamProtocol::Gemini => "Gemini",
    }
}

const fn upstream_label(value: UpstreamProtocol) -> &'static str {
    match value {
        UpstreamProtocol::Openai => "OpenAI",
        UpstreamProtocol::Responses => "Responses",
        UpstreamProtocol::Anthropic => "Anthropic",
        UpstreamProtocol::Gemini => "Gemini",
    }
}

const fn profile_label(value: UpstreamProfileType) -> &'static str {
    match value {
        UpstreamProfileType::Openai => "OpenAI",
        UpstreamProfileType::Gemini => "Gemini",
        UpstreamProfileType::Vertex => "Vertex",
        UpstreamProfileType::OpenaiCompatible => "OpenAICompatible",
        UpstreamProfileType::Anthropic => "Anthropic",
        UpstreamProfileType::Responses => "Responses",
        UpstreamProfileType::GeminiOpenai => "GeminiOpenAI",
    }
}

const fn endpoint_kind_label(value: EndpointKind) -> &'static str {
    match value {
        EndpointKind::Generation => "generation",
        EndpointKind::Utility => "utility",
        EndpointKind::Local => "local",
    }
}

const fn utility_execution_label(value: UtilityExecution) -> &'static str {
    match value {
        UtilityExecution::Local => "local",
        UtilityExecution::Upstream => "upstream",
    }
}

const fn incompatible_behavior_label(value: IncompatibleUpstreamBehavior) -> &'static str {
    match value {
        IncompatibleUpstreamBehavior::NotApplicable => "not_applicable",
        IncompatibleUpstreamBehavior::PreSendReject => "pre_send_reject",
    }
}

fn operation_contract_label(operation: &OpenAiWireOperationContract) -> String {
    format!(
        "{} (default {})",
        operation.availability.label(),
        if operation.default_enabled {
            "enabled"
        } else {
            "disabled"
        }
    )
}

const fn evidence_kind_label(value: EvidenceKind) -> &'static str {
    match value {
        EvidenceKind::Test => "test",
        EvidenceKind::Code => "code",
    }
}

const fn extension_location_label(value: ExtensionLocation) -> &'static str {
    match value {
        ExtensionLocation::TopLevel => "top_level",
    }
}

const fn error_envelope_label(value: ErrorEnvelope) -> &'static str {
    match value {
        ErrorEnvelope::OpenaiError => "openai_error",
        ErrorEnvelope::AnthropicError => "anthropic_error",
        ErrorEnvelope::GoogleRpcError => "google_rpc_error",
    }
}

fn verify_rendered(expected: &str, actual: &str) -> Result<(), String> {
    if expected == actual {
        Ok(())
    } else {
        Err(format!(
            "{GENERATED_RELATIVE_PATH} is stale; run `cargo run -p cyder-api --bin compatibility_matrix -- --write`"
        ))
    }
}

