use std::collections::BTreeSet;

use cyder_domain::channel::{ApiRequestContractId, ChannelRequestPolicy, ChannelRulesVersion};
use cyder_domain::enums::RequestOperation;

use super::*;
use crate::GenerationParameterAction;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GenerationLossLevel {
    Lossless,
    ControlledMinor,
}

/// Proof from the pure request-contract kernel, not a dispatch authorization.
/// Patch, credentials, governance and dispatch fencing remain service-owned.
/// The body is private and intentionally absent from Debug/Serde projections.
pub struct GenerationRequestAssessment {
    downstream_protocol: DownstreamProtocol,
    target_api: ChannelApiIdentity,
    target_contract: ApiRequestContractId,
    rules_version: ChannelRulesVersion,
    /// Frozen for this plan only. Read-only after Patch; never re-read from the
    /// database or global configuration.
    policy: ChannelRequestPolicy,
    loss_level: GenerationLossLevel,
    retained_actions: BTreeSet<GenerationParameterAction>,
    omitted_diagnostic_count: u64,
    strict_schema_required: bool,
    openrouter_chat_image_output_planned: bool,
    payload: Value,
}

impl fmt::Debug for GenerationRequestAssessment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GenerationRequestAssessment { body: [REDACTED] }")
    }
}

impl GenerationRequestAssessment {
    pub fn target_api(&self) -> ChannelApiIdentity {
        self.target_api
    }
    pub fn target_contract(&self) -> ApiRequestContractId {
        self.target_contract
    }
    pub fn rules_version(&self) -> ChannelRulesVersion {
        self.rules_version
    }
    pub const fn policy(&self) -> ChannelRequestPolicy {
        self.policy
    }
    pub fn loss_level(&self) -> GenerationLossLevel {
        self.loss_level
    }
    pub fn retained_parameter_actions(&self) -> &BTreeSet<GenerationParameterAction> {
        &self.retained_actions
    }
    /// Action presence is a bounded retained-fact view, not an exhaustive count.
    /// Loss classification instead uses the collector's complete outcome counts.
    pub fn omitted_diagnostic_count(&self) -> u64 {
        self.omitted_diagnostic_count
    }
    pub fn payload(&self) -> &Value {
        &self.payload
    }
    pub fn into_payload(self) -> Value {
        self.payload
    }

    /// Validate a target-contract Patch result against this frozen assessment.
    /// No normalization, API reselection or rewriting is performed here.
    /// Headers, authentication and the actual URL remain service-owned fences.
    pub fn validate_after_patch(&self, patched: &Value) -> Result<(), FinalRequestValidationError> {
        for field in ["model", "stream"] {
            if patched.get(field) != self.payload.get(field) {
                return Err(FinalRequestValidationError {
                    path: if field == "model" {
                        "/model"
                    } else {
                        "/stream"
                    },
                    reason: "cannot change a frozen gateway-owned field",
                });
            }
        }
        if self.target_contract.wire_protocol() == UpstreamProtocol::Openai
            && self.policy.forces_openai_stream_usage()
            && self.payload.get("stream") == Some(&Value::Bool(true))
            && patched.pointer("/stream_options/include_usage") != Some(&Value::Bool(true))
        {
            return Err(FinalRequestValidationError {
                path: "/stream_options/include_usage",
                reason: "gateway streaming usage collection must remain enabled",
            });
        }
        if self.target_contract.wire_protocol() == UpstreamProtocol::Responses
            && patched.get("store") != Some(&Value::Bool(false))
        {
            return Err(FinalRequestValidationError {
                path: "/store",
                reason: "gateway stateless response storage policy must remain explicit",
            });
        }
        if self.target_api.channel_type == cyder_domain::channel::ChannelType::Openrouter
            && self.target_api.api_id == cyder_domain::channel::ChannelApiId::ChatCompletions
        {
            let intent =
                crate::openrouter_images::classify_chat_output_intent(patched).map_err(|_| {
                    FinalRequestValidationError {
                        path: "/modalities",
                        reason: "OpenRouter chat output modalities must remain valid after Patch",
                    }
                })?;
            if intent == crate::openrouter_images::ChatOutputIntent::IncludesImage
                && !self.openrouter_chat_image_output_planned
            {
                return Err(FinalRequestValidationError {
                    path: "/modalities",
                    reason: "Patch cannot add image output beyond the frozen execution plan",
                });
            }
        }
        if self.strict_schema_required
            && self.target_contract.wire_protocol() == UpstreamProtocol::Gemini
        {
            if materialized_gemini_schema(patched).is_some_and(|schema| {
                !crate::transform::structured::gemini_strict_schema_is_portable(schema)
            }) {
                return Err(FinalRequestValidationError {
                    path: "/generationConfig",
                    reason: "strict schema has no declared equivalent Gemini mapping",
                });
            }
        }
        // Channel-owned rules run before the shared wire validation, so a Patch
        // that deletes the policy carrier or introduces a retargeting control is
        // refused even when the generic shape is still legal.
        if openrouter::owns_rules(self.target_api.channel_type) {
            openrouter::validate_target(patched, self.policy).map_err(|_| {
                FinalRequestValidationError {
                    path: "$",
                    reason: "OpenRouter request policy must survive Patch",
                }
            })?;
        }
        if opencode_zen::owns_rules(self.target_api.channel_type) {
            opencode_zen::validate_target(
                patched,
                self.policy,
                self.target_contract.wire_protocol(),
            )
            .map_err(|_| FinalRequestValidationError {
                path: "$",
                reason: "OpenCode Zen declared controls must survive Patch",
            })?;
        }
        if xai::owns_rules(self.target_api.channel_type) {
            xai::validate_target(patched, self.target_contract.wire_protocol())?;
        }
        if newapi::owns_rules(self.target_api.channel_type) {
            newapi::validate_target(patched, self.target_contract.wire_protocol())?;
        }
        validate_final_generation_request_for_downstream(
            patched,
            Some(self.downstream_protocol),
            self.target_contract.wire_protocol(),
            &self.target_api,
        )
    }
}

/// Evaluate exactly one declared generation API without network calls, provider
/// inference, candidate selection or retries. The physical upstream model and
/// stream mode have reliable service-owned sources and are not guessed here.
pub fn assess_generation_request(
    context: &crate::TransformContext,
    mut data: Value,
    downstream_protocol: DownstreamProtocol,
    target_api: ChannelApiIdentity,
    upstream_model: &str,
    is_stream: bool,
    policy: ChannelRequestPolicy,
) -> TransformResult<GenerationRequestAssessment> {
    let definition = target_api.definition().map_err(|_| rejected_api())?;
    if !definition.implements_operation(RequestOperation::Conversation)
        || (is_stream && !definition.supports_streaming)
        || upstream_model.trim().is_empty()
    {
        return Err(rejected_api());
    }
    if downstream_protocol != DownstreamProtocol::Gemini
        && !data
            .get("model")
            .and_then(Value::as_str)
            .is_some_and(|model| !model.trim().is_empty())
    {
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::Model,
            TransformReasonCode::InvalidProtocolShape,
            None,
        ));
    }
    if downstream_protocol != DownstreamProtocol::Gemini
        && data
            .get("stream")
            .filter(|value| !value.is_null())
            .is_some_and(|value| value.as_bool() != Some(is_stream))
    {
        return Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::InvalidProtocolShape,
            None,
        ));
    }
    if target_api.channel_type == cyder_domain::channel::ChannelType::Clinepass {
        clinepass::validate_upstream_model(upstream_model)?;
        super::controls::validate_explicit_controls(downstream_protocol, &data)?;
        clinepass::validate_source(&data, downstream_protocol)?;
    }
    if target_api.channel_type == cyder_domain::channel::ChannelType::Cliproxyapi {
        cliproxyapi::validate_source(&data, downstream_protocol, definition.request_contract)?;
    }
    if openrouter::owns_rules(target_api.channel_type) {
        openrouter::validate_source(&data, policy)?;
    }
    if opencode_zen::owns_rules(target_api.channel_type) {
        opencode_zen::validate_source(&data, policy, downstream_protocol)?;
    }
    if xai::owns_rules(target_api.channel_type) {
        xai::validate_source(&data, downstream_protocol, definition.request_contract)?;
    }
    if newapi::owns_rules(target_api.channel_type) {
        newapi::validate_source(&data, downstream_protocol)?;
    }
    let wire = definition.request_contract.wire_protocol();
    let strict_schema_required = match downstream_protocol {
        DownstreamProtocol::Openai => {
            data.pointer("/response_format/json_schema/strict") == Some(&Value::Bool(true))
        }
        DownstreamProtocol::Responses => {
            data.pointer("/text/format/strict") == Some(&Value::Bool(true))
        }
        DownstreamProtocol::Anthropic => {
            data.pointer("/output_config/format/type")
                .and_then(Value::as_str)
                == Some("json_schema")
        }
        DownstreamProtocol::Gemini => false, // Native same-contract extensions remain raw.
    };
    let mut source_controls = None;
    let siliconflow_policy =
        if target_api.channel_type == cyder_domain::channel::ChannelType::Siliconflow {
            Some(siliconflow::take(
                &mut data,
                downstream_protocol,
                definition.request_contract,
            )?)
        } else {
            None
        };
    let reasoning_intent =
        if target_api.channel_type == cyder_domain::channel::ChannelType::Deepseek {
            deepseek::validate_source(&data, downstream_protocol)?;
            source_controls = Some(deepseek::take_source_controls(
                &mut data,
                downstream_protocol,
                definition.request_contract,
            )?);
            deepseek::take_reasoning_intent(&mut data, downstream_protocol)?
        } else {
            None
        };
    let transformed = if target_api.channel_type == cyder_domain::channel::ChannelType::Deepseek {
        super::transform::transform_deepseek_request_data(
            context,
            data,
            downstream_protocol,
            wire,
            is_stream,
        )
    } else if target_api.channel_type == cyder_domain::channel::ChannelType::Clinepass {
        super::transform::transform_clinepass_request_data(
            context,
            data,
            downstream_protocol,
            wire,
            is_stream,
        )
    } else if openrouter::owns_rules(target_api.channel_type)
        || opencode_zen::owns_rules(target_api.channel_type)
    {
        super::transform::transform_request_data_with_policy(
            context,
            data,
            downstream_protocol,
            wire,
            is_stream,
            policy,
        )
    } else {
        transform_request_data(context, data, downstream_protocol, wire, is_stream)
    };
    let mut transformed = match transformed {
        Ok(success) => success,
        Err(mut failure) => {
            if let Some(controls) = &source_controls {
                failure.summary =
                    merge_transform_summaries([controls.summary().clone(), failure.summary]);
            }
            return Err(failure);
        }
    };
    if target_api.channel_type == cyder_domain::channel::ChannelType::Deepseek {
        if let Some(controls) = source_controls {
            let controls = controls.apply(&mut transformed.value, definition.request_contract);
            transformed.summary = merge_transform_summaries([transformed.summary, controls]);
        }
        if let Some(intent) = reasoning_intent {
            let reasoning = intent.apply(&mut transformed.value, definition.request_contract);
            transformed.summary = merge_transform_summaries([transformed.summary, reasoning]);
        }
        let policy = deepseek::normalize_controls(
            &mut transformed.value,
            definition.request_contract,
            downstream_protocol,
        );
        transformed.summary = merge_transform_summaries([transformed.summary, policy]);
        if let Some(object) = transformed.value.as_object_mut() {
            object.insert("stream".to_owned(), Value::Bool(is_stream));
        }
    }
    if let Some(policy) = siliconflow_policy {
        let policy = policy.apply(
            &mut transformed.value,
            definition.request_contract,
            is_stream,
        )?;
        transformed.summary = merge_transform_summaries([transformed.summary, policy]);
    }
    let mut gateway_facts = Vec::with_capacity(2);
    if target_api.channel_type == cyder_domain::channel::ChannelType::Clinepass {
        let object = transformed.value.as_object_mut().ok_or_else(rejected_api)?;
        if object.get("stream") != Some(&Value::Bool(is_stream)) {
            object.insert("stream".to_owned(), Value::Bool(is_stream));
            gateway_facts.push(gateway_fact(
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            ));
        }
    }
    if target_api.channel_type == cyder_domain::channel::ChannelType::Cliproxyapi
        && wire != UpstreamProtocol::Gemini
    {
        let object = transformed.value.as_object_mut().ok_or_else(rejected_api)?;
        if object.get("stream") != Some(&Value::Bool(is_stream)) {
            object.insert("stream".to_owned(), Value::Bool(is_stream));
            gateway_facts.push(gateway_fact(
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            ));
        }
    }

    if openrouter::owns_rules(target_api.channel_type) {
        openrouter::apply_target_policy(&mut transformed.value, policy)?;
    }
    if opencode_zen::owns_rules(target_api.channel_type) {
        opencode_zen::apply_target_policy(&mut transformed.value, policy)?;
    }
    if wire != UpstreamProtocol::Gemini {
        let object = transformed.value.as_object_mut().ok_or_else(rejected_api)?;
        if object.get("model").and_then(Value::as_str) != Some(upstream_model) {
            object.insert("model".to_owned(), Value::String(upstream_model.to_owned()));
            gateway_facts.push(gateway_fact(
                TransformSemanticUnit::Model,
                TransformReasonCode::PolicyOverride,
            ));
        }
        if is_stream && object.get("stream") != Some(&Value::Bool(true)) {
            object.insert("stream".to_owned(), Value::Bool(true));
            gateway_facts.push(gateway_fact(
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::SyntheticEnvelope,
            ));
        }
    }
    let gateway_summary = {
        let mut collector = crate::TransformDiagnosticCollector::default();
        for fact in gateway_facts {
            collector.record(fact);
        }
        collector.snapshot()
    };
    transformed.summary = merge_transform_summaries([transformed.summary, gateway_summary]);
    if target_api.channel_type == cyder_domain::channel::ChannelType::Gemini
        && wire == UpstreamProtocol::Openai
        && transformed
            .value
            .pointer("/response_format/json_schema/strict")
            == Some(&Value::Bool(true))
        && transformed
            .value
            .pointer("/response_format/json_schema/schema")
            .is_some_and(|schema| {
                !crate::transform::structured::gemini_strict_schema_is_portable(schema)
            })
    {
        let mut failure = transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestEncode,
            TransformSemanticUnit::StructuredOutput,
            TransformReasonCode::StrictSchemaConstraintNotPortable,
            None,
        );
        failure.summary = merge_transform_summaries([transformed.summary, failure.summary]);
        return Err(failure);
    }
    // Final validation applies supplier-specific constraints independently from
    // shared wire codecs. It cannot trigger a second transform or another API.
    // Keep already-applied gateway treatment facts even when this check refuses.
    if let Err(error) = validate_final_generation_request_for_downstream(
        &transformed.value,
        Some(downstream_protocol),
        wire,
        &target_api,
    ) {
        let (unit, reason) = match error.path {
            "/response_format" | "/response_format/type" | "/output_config/format" => (
                TransformSemanticUnit::StructuredOutput,
                TransformReasonCode::StrictSchemaConstraintNotPortable,
            ),
            "/tools/*/strict" | "/tools/*/function/strict" => (
                TransformSemanticUnit::ToolDefinitions,
                TransformReasonCode::ToolStrictnessNotPortable,
            ),
            "/parallel_tool_calls" | "/tool_choice/disable_parallel_tool_use" => (
                TransformSemanticUnit::ToolDefinitions,
                TransformReasonCode::ParallelToolPolicyNotPortable,
            ),
            "/messages/*/reasoning_content"
            | "/reasoning/effort"
            | "/reasoning_effort"
            | "/output_config/effort" => (
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
            ),
            "/messages/*/content/*" | "/content/media" => (
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::UnsupportedContent,
            ),
            _ => (
                TransformSemanticUnit::RequestEnvelope,
                TransformReasonCode::InvalidProtocolShape,
            ),
        };
        let mut failure = transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestEncode,
            unit,
            reason,
            None,
        );
        failure.summary = merge_transform_summaries([transformed.summary, failure.summary]);
        failure.request_validation = Some(error);
        return Err(failure);
    }
    let forbidden_outcomes = [
        TransformOutcomeKind::ControlledLossMajor,
        TransformOutcomeKind::ObservationDegraded,
        TransformOutcomeKind::ExplicitReject,
        TransformOutcomeKind::FatalError,
    ];
    let rejected_issue = transformed
        .summary
        .issue_groups_in_sequence()
        .into_iter()
        .find(|group| forbidden_outcomes.contains(&group.key.outcome))
        .map(|group| group.key);
    if let Some(issue) = rejected_issue {
        let mut failure = transform_failure(
            TransformFailureOrigin::TargetCapability,
            issue.phase,
            issue.semantic_unit,
            issue.reason_code,
            None,
        );
        failure.summary = merge_transform_summaries([transformed.summary, failure.summary]);
        return Err(failure);
    }
    let loss_level = if transformed
        .summary
        .outcome_counts
        .get(&TransformOutcomeKind::ControlledLossMinor)
        .copied()
        .unwrap_or(0)
        == 0
    {
        GenerationLossLevel::Lossless
    } else {
        GenerationLossLevel::ControlledMinor
    };
    let openrouter_chat_image_output_planned = if target_api.channel_type
        == cyder_domain::channel::ChannelType::Openrouter
        && target_api.api_id == cyder_domain::channel::ChannelApiId::ChatCompletions
    {
        match crate::openrouter_images::classify_chat_output_intent(&transformed.value) {
            Ok(intent) => intent == crate::openrouter_images::ChatOutputIntent::IncludesImage,
            Err(_) => {
                let mut failure = transform_failure(
                    TransformFailureOrigin::TargetCapability,
                    TransformPhase::RequestEncode,
                    TransformSemanticUnit::RequestEnvelope,
                    TransformReasonCode::InvalidProtocolShape,
                    None,
                );
                failure.summary = merge_transform_summaries([transformed.summary, failure.summary]);
                return Err(failure);
            }
        }
    } else {
        false
    };
    let assessment = GenerationRequestAssessment {
        downstream_protocol,
        target_api,
        target_contract: definition.request_contract,
        rules_version: target_api.channel_type.definition().rules_version,
        policy,
        loss_level,
        retained_actions: transformed
            .summary
            .facts
            .iter()
            .map(GenerationParameterAction::for_fact)
            .collect(),
        omitted_diagnostic_count: transformed.summary.dropped_diagnostic_count,
        strict_schema_required,
        openrouter_chat_image_output_planned,
        payload: transformed.value,
    };
    Ok(crate::transform::TransformSuccess {
        value: assessment,
        summary: transformed.summary,
    })
}

fn materialized_gemini_schema(data: &Value) -> Option<&Value> {
    data.pointer("/generationConfig/responseJsonSchema")
        .or_else(|| data.pointer("/generationConfig/responseSchema"))
        .or_else(|| data.pointer("/generationConfig/responseFormat/text/schema"))
        .filter(|value| !value.is_null())
}

fn gateway_fact(
    unit: TransformSemanticUnit,
    reason: TransformReasonCode,
) -> crate::TransformDiagnosticFact {
    crate::TransformDiagnosticFact {
        sequence: 0,
        phase: TransformPhase::RequestEncode,
        semantic_unit: unit,
        outcome: TransformOutcomeKind::Lossless,
        action: TransformAction::Synthesize,
        reason_code: reason,
        safe_summary: None,
    }
}

fn rejected_api() -> TransformFailure {
    transform_failure(
        TransformFailureOrigin::TargetCapability,
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
        TransformReasonCode::InvalidProtocolShape,
        None,
    )
}

#[cfg(test)]
mod tests;
