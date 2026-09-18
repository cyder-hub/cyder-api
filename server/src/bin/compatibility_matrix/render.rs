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
    writeln!(
        output,
        "\nEvidence rows with R1—R9 release IDs are frozen historical labels. Source/Profile terminology inside those rows describes the contract proved at that release and is not a current configuration authority; current execution is owned by the R10.3 Channel contract below."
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
            .strict_target_contract_exception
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

    let channel_contract = &matrix.channel_contract;
    writeln!(output, "\n## Channel contract\n").unwrap();
    writeln!(
        output,
        "- Owner: `{}`; instances are `{}` owned; APIs are `{}` and their mutability is `{}`.",
        channel_contract.owner,
        channel_contract.instance_owner,
        channel_contract.api_owner,
        channel_contract.api_mutability,
    )
    .unwrap();
    writeln!(
        output,
        "- Selection order: `{}`; retry or fallback is absent: `{}`. Credentials remain `{}` scoped and `{}`; models are `{}`.",
        channel_contract.selection_order.join(" -> "),
        channel_contract.no_retry_or_fallback,
        channel_contract.credential_scope,
        channel_contract.credential_representation,
        channel_contract.model_scope,
    )
    .unwrap();
    writeln!(
        output,
        "- Request Patch scope: `{}`; ordinary Portable state: `{}`.",
        channel_contract.request_patch_scope,
        channel_contract.portable_state,
    )
    .unwrap();
    writeln!(
        output,
        "- Evidence: {}.",
        channel_contract.evidence.join(", ")
    )
    .unwrap();

    writeln!(output, "\n## Code-owned channels and APIs\n").unwrap();
    writeln!(
        output,
        "| Channel | Rules | Credential | Config | Default API root | Override | API | Request contract | Operation | Wire | Stream | Default generation | Auth | Endpoint | Constraint | Response adapter |"
    )
    .unwrap();
    writeln!(
        output,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    )
    .unwrap();
    for channel in &matrix.channels {
        for api in &channel.apis {
            writeln!(
                output,
                "| {} | `{}` | `{}` | `{}` | {} | `{}` | `{}` | `{}` | `{}` | {} | `{}` | `{}` | `{}` | `{}` | `{}` | `{}` |",
                channel_label(channel.channel_type),
                channel.rules_version,
                channel.credential_form,
                channel.config_shape,
                channel
                    .default_base_url
                    .as_deref()
                    .unwrap_or("required explicit / deployment"),
                channel.allows_base_url_override,
                api.api_id.as_str(),
                api.request_contract,
                api.operation.as_str(),
                upstream_label(api.upstream_protocol),
                api.supports_streaming,
                api.default_generation,
                api.auth,
                api.endpoint,
                api.constraint_policy,
                api.response_adapter,
            )
            .unwrap();
        }
    }

    let r103 = &matrix.r103_contract;
    writeln!(output, "\n## R10.3 channel generation boundaries\n").unwrap();
    writeln!(output, "Config V{} / Rules V{} are current; Rules V{} and Provider V1 remain historical readers. Instance policies configure the default and disabled generation APIs; Utility APIs remain independent. Selection above applies only after enabled and semantic eligibility checks. The code-owned default column is the initial policy default, not an immutable administrator setting.\n", r103.config_structure_version, r103.current_rules_version, r103.historical_rules_version).unwrap();
    writeln!(output, "The R3.15 same-wire passthrough contract above applies to ordinary channels. DeepSeek and ClinePass use strict channel response validation. ClinePass non-streaming responses require boolean `success: true` and a valid completion in `data`; both content and usage come from `data`. Downstream receives the unwrapped completion. Streaming uses flat SSE. Upstream Artifact preserves original wrapper bytes; downstream Artifact preserves actual delivered bytes. Platform cost and routing metadata do not determine gateway pricing or dispatch identity.\n").unwrap();
    writeln!(output, "This table covers local fixtures and mock dispatch, with SQLite and guarded PostgreSQL persistence. Model availability, image permissions, paid account behavior and external S3 have not been tested. Plain thought support does not imply support for vendor-signed or opaque cross-wire reasoning. Typed JSON history means the Gemini object-result fixture; text tool results remain governed by their own request contracts. JSON Schema coverage here is non-streaming.\n").unwrap();
    writeln!(output, "| Channel | API | Downstream | Usage producer | Text + SSE | Thought + two tools | Typed JSON tool history | JSON Schema | URL + inline images | Audio/document | Error/EOF/cancel | Financial + four Artifacts |").unwrap();
    writeln!(output, "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |").unwrap();
    for cell in &matrix.channel_generation_cells {
        writeln!(output, "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |", cell.channel_type.as_str(), cell.api_id.as_str(), downstream_label(cell.downstream), cell.producer_profile.as_str(), cell.text_and_stream, cell.thinking_and_two_tools, cell.typed_json_tool_history, cell.json_schema, cell.url_and_inline_images, cell.audio_and_documents, cell.failure_eof_cancel, cell.financial_artifacts).unwrap();
    }
    writeln!(output, "\nAutomated R10.3 feature evidence: {}.\n", r103.evidence.join(", ")).unwrap();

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
    writeln!(
        output,
        "R3–R9 IDs and test references are frozen historical release labels. Words such as `source` or `profile` inside those identifiers do not describe a current runtime authority; current routing and execution authority is the R10.3 Channel contract above.\n"
    )
    .unwrap();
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

const fn channel_label(value: ChannelType) -> &'static str {
    match value {
        ChannelType::Openai => "OpenAI",
        ChannelType::Anthropic => "Anthropic",
        ChannelType::Gemini => "Gemini",
        ChannelType::VertexAi => "VertexAI",
        ChannelType::OpenaiCompatible => "OpenAICompatible",
        ChannelType::ResponsesCompatible => "ResponsesCompatible",
        ChannelType::AnthropicCompatible => "AnthropicCompatible",
        ChannelType::GeminiCompatible => "GeminiCompatible",
        ChannelType::Deepseek => "Deepseek",
        ChannelType::Clinepass => "Clinepass",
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
