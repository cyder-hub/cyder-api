use serde::Serialize;
use serde_json::Value;

use super::{ApiRequestContractId, ChannelType};
use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ChannelParameterRuleId {
    TemperatureRange,
    ProbabilityRange,
    PositiveInteger,
    NonNegativeInteger,
    GeminiOpenaiTokenBiasUnsupported,
    InvalidRuleJson,
    RuleBudget,
    KnownParameterShape,
}

/// Bounded code-owned control names/rule IDs, never the rejected value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChannelParameterViolation {
    pub rule_id: ChannelParameterRuleId,
    pub target: &'static str,
}

/// Known control validation, not recursive business-JSON filtering.
/// Model-dependent constraints and cross-contract semantics remain additional
/// planner checks; this function guesses neither capabilities nor defaults.
pub fn validate_channel_parameter_value(
    channel: ChannelType,
    contract: ApiRequestContractId,
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    use ApiRequestContractId as C;
    use ChannelParameterRuleId as R;
    // Gateway policy: no declared/tested Gemini token-ID bias mapping. This is
    // not a claim that every remote compatibility implementation rejects it.
    if channel == ChannelType::Gemini
        && contract == C::ChatCompletions
        && (target == "/logit_bias" || target.starts_with("/logit_bias/"))
    {
        return Err(ChannelParameterViolation {
            rule_id: R::GeminiOpenaiTokenBiasUnsupported,
            target: "/logit_bias",
        });
    }
    let numeric_controls: &[&'static str] = match contract {
        C::ChatCompletions => &[
            "/temperature",
            "/top_p",
            "/n",
            "/max_tokens",
            "/max_completion_tokens",
        ],
        C::Responses => &["/temperature", "/top_p", "/max_output_tokens"],
        C::AnthropicMessages => &["/temperature", "/top_p", "/top_k", "/max_tokens"],
        C::GeminiGenerateContent => &[
            "/generationConfig/temperature",
            "/generationConfig/topP",
            "/generationConfig/topK",
            "/generationConfig/maxOutputTokens",
        ],
        _ => &[],
    };
    for control in numeric_controls {
        if target
            .strip_prefix(control)
            .is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(ChannelParameterViolation {
                rule_id: R::KnownParameterShape,
                target: control,
            });
        }
    }
    let rule = match (contract, target) {
        (C::AnthropicMessages, "/temperature") => Some((R::TemperatureRange, "/temperature", 1.0)),
        (C::ChatCompletions | C::Responses, "/temperature") => {
            Some((R::TemperatureRange, "/temperature", 2.0))
        }
        (C::GeminiGenerateContent, "/generationConfig/temperature") => {
            Some((R::TemperatureRange, "/generationConfig/temperature", 2.0))
        }
        (C::ChatCompletions | C::Responses | C::AnthropicMessages, "/top_p") => {
            Some((R::ProbabilityRange, "/top_p", 1.0))
        }
        (C::GeminiGenerateContent, "/generationConfig/topP") => {
            Some((R::ProbabilityRange, "/generationConfig/topP", 1.0))
        }
        (C::ChatCompletions | C::AnthropicMessages, "/max_tokens") => {
            Some((R::PositiveInteger, "/max_tokens", 0.0))
        }
        (C::ChatCompletions, "/max_completion_tokens") => {
            Some((R::PositiveInteger, "/max_completion_tokens", 0.0))
        }
        (C::Responses, "/max_output_tokens") => {
            Some((R::PositiveInteger, "/max_output_tokens", 0.0))
        }
        (C::ChatCompletions, "/n") => Some((R::PositiveInteger, "/n", 0.0)),
        (C::GeminiGenerateContent, "/generationConfig/maxOutputTokens") => {
            Some((R::PositiveInteger, "/generationConfig/maxOutputTokens", 0.0))
        }
        (C::AnthropicMessages, "/top_k") => Some((R::NonNegativeInteger, "/top_k", 0.0)),
        (C::GeminiGenerateContent, "/generationConfig/topK") => {
            Some((R::NonNegativeInteger, "/generationConfig/topK", 0.0))
        }
        _ => None,
    };
    let Some((rule_id, target, maximum)) = rule else {
        return Ok(());
    };
    let valid = match rule_id {
        R::TemperatureRange | R::ProbabilityRange => value
            .as_f64()
            .is_some_and(|v| v.is_finite() && v >= 0.0 && v <= maximum),
        R::PositiveInteger => value.as_u64().is_some_and(|v| v > 0),
        R::NonNegativeInteger => value.as_u64().is_some(),
        R::GeminiOpenaiTokenBiasUnsupported
        | R::InvalidRuleJson
        | R::RuleBudget
        | R::KnownParameterShape => false,
    };
    if valid {
        Ok(())
    } else {
        Err(ChannelParameterViolation { rule_id, target })
    }
}

pub fn validate_channel_patch_parameter(
    channel: ChannelType,
    contract: ApiRequestContractId,
    placement: RequestPatchPlacement,
    target: &str,
    operation: RequestPatchOperation,
    value_json: Option<&str>,
) -> Result<(), ChannelParameterViolation> {
    if placement != RequestPatchPlacement::Body || operation != RequestPatchOperation::Set {
        return Ok(());
    }
    // Open extension values are not transformed, stripped or given defaults.
    let value = value_json
        .and_then(|v| serde_json::from_str(v).ok())
        .ok_or(ChannelParameterViolation {
            rule_id: ChannelParameterRuleId::InvalidRuleJson,
            target: "BODY_RULE",
        })?;
    validate_channel_parameter_value(channel, contract, target, &value)
}
