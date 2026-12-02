use serde::Serialize;
use serde_json::Value;

use super::{ApiRequestContractId, ChannelType};
use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

mod ollama_cloud;
pub use ollama_cloud::validate_ollama_cloud_request;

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
    DeepseekUnsupportedControl,
    DeepseekControlShape,
    ClinepassControlShape,
    ClinepassUnsupportedControl,
    CliproxyapiControlShape,
    SiliconflowControlShape,
    SiliconflowUnsupportedControl,
    OllamaCloudStructuredOutput,
    OllamaCloudForcedToolChoice,
    OllamaCloudUnsupportedTool,
    OllamaCloudUnsupportedToolReplay,
    OllamaCloudRemoteImage,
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
    if channel == ChannelType::Deepseek {
        validate_deepseek_parameter_value(contract, target, value)?;
    }
    if channel == ChannelType::Clinepass && contract == C::ChatCompletions {
        validate_clinepass_parameter_value(target, value)?;
        if value.is_null()
            && !matches!(target, "/model" | "/stream")
            && target
                .strip_prefix('/')
                .is_some_and(|field| !field.contains('/'))
        {
            return Ok(());
        }
    }
    if channel == ChannelType::Cliproxyapi && contract == C::ChatCompletions {
        if target == "/repetition_penalty" {
            if value.is_null()
                || value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && value > 0.0 && value <= 2.0)
            {
                return Ok(());
            }
            return Err(ChannelParameterViolation {
                rule_id: R::CliproxyapiControlShape,
                target: "/repetition_penalty",
            });
        }
        if target.starts_with("/repetition_penalty/") {
            return Err(ChannelParameterViolation {
                rule_id: R::CliproxyapiControlShape,
                target: "/repetition_penalty",
            });
        }
    }
    if channel == ChannelType::Cliproxyapi
        && matches!(contract, C::ImagesGenerations | C::ImagesEdits)
    {
        validate_cliproxyapi_images_parameter_value(target, value)?;
    }
    if channel == ChannelType::Siliconflow {
        validate_siliconflow_parameter_value(contract, target, value)?;
        if contract == C::AnthropicMessages && target == "/top_k" {
            return Ok(());
        }
    }
    if channel == ChannelType::OllamaCloud {
        ollama_cloud::validate_patch_value(contract, target, value)?;
    }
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
        (C::AnthropicMessages, "/temperature") => Some((
            R::TemperatureRange,
            "/temperature",
            if matches!(channel, ChannelType::Deepseek | ChannelType::Siliconflow) {
                2.0
            } else {
                1.0
            },
        )),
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
        | R::KnownParameterShape
        | R::DeepseekUnsupportedControl
        | R::DeepseekControlShape
        | R::ClinepassControlShape
        | R::ClinepassUnsupportedControl
        | R::CliproxyapiControlShape
        | R::SiliconflowControlShape
        | R::SiliconflowUnsupportedControl
        | R::OllamaCloudStructuredOutput
        | R::OllamaCloudForcedToolChoice
        | R::OllamaCloudUnsupportedTool
        | R::OllamaCloudUnsupportedToolReplay
        | R::OllamaCloudRemoteImage => false,
    };
    if valid {
        Ok(())
    } else {
        Err(ChannelParameterViolation { rule_id, target })
    }
}

fn validate_cliproxyapi_images_parameter_value(
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    use ChannelParameterRuleId as R;

    let shape = |target| ChannelParameterViolation {
        rule_id: R::CliproxyapiControlShape,
        target,
    };
    let root = target
        .strip_prefix('/')
        .and_then(|path| path.split('/').next())
        .unwrap_or_default();
    if matches!(
        root,
        "api_key"
            | "authorization"
            | "base_url"
            | "batch_size"
            | "endpoint"
            | "headers"
            | "host"
            | "method"
            | "path"
            | "proxy"
            | "url"
    ) {
        return Err(shape("IMAGE_REQUEST_CONTROL"));
    }
    if matches!(
        root,
        "seed"
            | "negative_prompt"
            | "num_inference_steps"
            | "guidance_scale"
            | "cfg"
            | "response_format"
    ) && target != format!("/{root}")
    {
        return Err(shape("IMAGE_SCALAR_CONTROL"));
    }
    match target {
        "/seed"
            if !value
                .as_u64()
                .is_some_and(|value| value <= u64::from(u32::MAX)) =>
        {
            Err(shape("/seed"))
        }
        "/negative_prompt"
            if !value.as_str().is_some_and(|value| {
                value.len() <= 16 * 1024 && !value.chars().any(char::is_control)
            }) =>
        {
            Err(shape("/negative_prompt"))
        }
        "/num_inference_steps"
            if !value
                .as_u64()
                .is_some_and(|value| (1..=1_000).contains(&value)) =>
        {
            Err(shape("/num_inference_steps"))
        }
        "/guidance_scale" | "/cfg"
            if !value
                .as_f64()
                .is_some_and(|value| value.is_finite() && (0.0..=100.0).contains(&value)) =>
        {
            Err(shape("IMAGE_SCALE"))
        }
        "/response_format" if !matches!(value.as_str(), Some("url" | "b64_json")) => {
            Err(shape("/response_format"))
        }
        _ => Ok(()),
    }
}

fn siliconflow_request_control_declared(contract: ApiRequestContractId, field: &str) -> bool {
    use ApiRequestContractId as C;
    let fields: &[&str] = match contract {
        C::ChatCompletions => &[
            "model",
            "messages",
            "stream",
            "stream_options",
            "max_tokens",
            "enable_thinking",
            "thinking_budget",
            "reasoning_effort",
            "min_p",
            "stop",
            "temperature",
            "top_p",
            "top_k",
            "frequency_penalty",
            "n",
            "response_format",
            "tools",
            "tool_choice",
        ],
        C::AnthropicMessages => &[
            "model",
            "messages",
            "system",
            "stream",
            "max_tokens",
            "temperature",
            "top_p",
            "top_k",
            "stop_sequences",
            "tools",
            "tool_choice",
            "thinking",
        ],
        _ => return true,
    };
    fields.contains(&field)
}

fn validate_siliconflow_parameter_value(
    contract: ApiRequestContractId,
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    use ApiRequestContractId as C;
    use ChannelParameterRuleId as R;
    let shape = |target| ChannelParameterViolation {
        rule_id: R::SiliconflowControlShape,
        target,
    };
    let unsupported = |target| ChannelParameterViolation {
        rule_id: R::SiliconflowUnsupportedControl,
        target,
    };
    if contract == C::SiliconflowImages {
        let declared = [
            "model",
            "prompt",
            "image",
            "image2",
            "image3",
            "image_size",
            "seed",
            "negative_prompt",
            "num_inference_steps",
            "guidance_scale",
            "cfg",
        ];
        let root = target
            .strip_prefix('/')
            .and_then(|path| path.split('/').next())
            .unwrap_or_default();
        if !declared.contains(&root) {
            return Err(unsupported("IMAGE_REQUEST_CONTROL"));
        }
        if target
            .strip_prefix(&format!("/{root}"))
            .is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(shape("IMAGE_SCALAR_CONTROL"));
        }
        let text = || {
            value.as_str().is_some_and(|value| {
                !value.is_empty()
                    && value.len() <= 16 * 1024
                    && !value.chars().any(char::is_control)
            })
        };
        let image = || {
            value.as_str().is_some_and(|value| {
                value.starts_with("https://")
                    || value.starts_with("http://")
                    || value.starts_with("data:image/")
            })
        };
        return match target {
            "/model" | "/prompt" | "/image_size" if !text() => Err(shape("IMAGE_TEXT")),
            "/negative_prompt"
                if !value.as_str().is_some_and(|value| {
                    value.len() <= 16 * 1024 && !value.chars().any(char::is_control)
                }) =>
            {
                Err(shape("/negative_prompt"))
            }
            "/image" | "/image2" | "/image3" if !image() => Err(shape("IMAGE_REFERENCE")),
            "/seed" if !value.as_u64().is_some_and(|value| value <= 9_999_999_999) => {
                Err(shape("/seed"))
            }
            "/num_inference_steps"
                if !value
                    .as_u64()
                    .is_some_and(|value| (1..=100).contains(&value)) =>
            {
                Err(shape("/num_inference_steps"))
            }
            "/guidance_scale"
                if !value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && (0.0..=20.0).contains(&value)) =>
            {
                Err(shape("/guidance_scale"))
            }
            "/cfg"
                if !value
                    .as_f64()
                    .is_some_and(|value| value.is_finite() && (0.1..=20.0).contains(&value)) =>
            {
                Err(shape("/cfg"))
            }
            _ => Ok(()),
        };
    }
    if target
        .strip_prefix('/')
        .and_then(|path| path.split('/').next())
        .is_some_and(|root| !siliconflow_request_control_declared(contract, root))
    {
        return Err(unsupported("REQUEST_CONTROL"));
    }
    if target == "/repetition_penalty" || target.starts_with("/repetition_penalty/") {
        return Err(unsupported("/repetition_penalty"));
    }
    let bounded = |minimum: f64, maximum: f64| {
        value
            .as_f64()
            .is_some_and(|number| number.is_finite() && (minimum..=maximum).contains(&number))
    };
    match (contract, target) {
        (C::ChatCompletions, "/enable_thinking") if !value.is_boolean() => {
            Err(shape("/enable_thinking"))
        }
        (C::ChatCompletions, "/thinking_budget")
            if !value
                .as_u64()
                .is_some_and(|budget| (128..=32_768).contains(&budget)) =>
        {
            Err(shape("/thinking_budget"))
        }
        (C::ChatCompletions, "/reasoning_effort")
            if !matches!(value.as_str(), Some("high" | "max")) =>
        {
            Err(shape("/reasoning_effort"))
        }
        (C::ChatCompletions, "/min_p") if !bounded(0.0, 1.0) => Err(shape("/min_p")),
        (C::ChatCompletions, "/top_k") if !bounded(0.0, 100.0) => Err(shape("/top_k")),
        (C::ChatCompletions, "/frequency_penalty") if !bounded(-2.0, 2.0) => {
            Err(shape("/frequency_penalty"))
        }
        (C::AnthropicMessages, "/temperature") if !bounded(0.0, 2.0) => Err(shape("/temperature")),
        (C::AnthropicMessages, "/top_k") if !bounded(0.0, 100.0) => Err(shape("/top_k")),
        (C::AnthropicMessages, "/thinking") => {
            let Some(thinking) = value.as_object() else {
                return Err(shape("/thinking"));
            };
            let valid = match thinking.get("type").and_then(Value::as_str) {
                Some("disabled") => thinking.len() == 1,
                Some("enabled") => {
                    thinking.len() == 2
                        && thinking
                            .get("budget_tokens")
                            .and_then(Value::as_u64)
                            .is_some()
                }
                _ => false,
            };
            if valid {
                Ok(())
            } else {
                Err(shape("/thinking"))
            }
        }
        (C::AnthropicMessages, "/thinking/type")
            if !matches!(value.as_str(), Some("enabled" | "disabled")) =>
        {
            Err(shape("/thinking/type"))
        }
        (C::AnthropicMessages, "/thinking/budget_tokens") if value.as_u64().is_none() => {
            Err(shape("/thinking/budget_tokens"))
        }
        // These two ranges intentionally differ from the generic Anthropic
        // profile, so stop before the shared fallback applies its ranges.
        (C::AnthropicMessages, "/temperature" | "/top_k") => Ok(()),
        _ => Ok(()),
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

/// The same individual-control authority serves Patch admission and the
/// materialized DeepSeek request. Cross-field and history checks stay in the
/// request kernel, which has the complete target payload.
pub fn deepseek_request_control_declared(contract: ApiRequestContractId, field: &str) -> bool {
    use ApiRequestContractId as C;
    let fields: &[&str] = match contract {
        C::ChatCompletions => &[
            "model",
            "messages",
            "stream",
            "stream_options",
            "thinking",
            "reasoning_effort",
            "max_tokens",
            "response_format",
            "stop",
            "temperature",
            "top_p",
            "tools",
            "tool_choice",
            "logprobs",
            "top_logprobs",
            "user_id",
            "n",
            "parallel_tool_calls",
            "presence_penalty",
            "frequency_penalty",
            "user",
        ],
        C::Responses => &[
            "model",
            "input",
            "instructions",
            "stream",
            "max_output_tokens",
            "temperature",
            "top_p",
            "top_logprobs",
            "tools",
            "tool_choice",
            "reasoning",
            "text",
            "user",
            "parallel_tool_calls",
            "store",
            "background",
            "previous_response_id",
            "conversation",
            "metadata",
            "include",
            "prompt",
            "truncation",
            "service_tier",
            "safety_identifier",
            "prompt_cache_key",
            "prompt_cache_retention",
            "context_management",
            "stream_options",
            "max_tool_calls",
            "presence_penalty",
            "frequency_penalty",
        ],
        C::AnthropicMessages => &[
            "model",
            "messages",
            "max_tokens",
            "system",
            "tools",
            "tool_choice",
            "temperature",
            "top_p",
            "top_k",
            "stop_sequences",
            "stream",
            "metadata",
            "thinking",
            "output_config",
            "container",
            "mcp_servers",
            "service_tier",
        ],
        _ => return true, // Source numeric validation also uses the Gemini contract.
    };
    fields.contains(&field)
}

fn validate_deepseek_parameter_value(
    contract: ApiRequestContractId,
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    use ApiRequestContractId as C;
    use ChannelParameterRuleId as R;
    let unsupported = |target| ChannelParameterViolation {
        rule_id: R::DeepseekUnsupportedControl,
        target,
    };
    let shape = |target| ChannelParameterViolation {
        rule_id: R::DeepseekControlShape,
        target,
    };
    if target
        .strip_prefix('/')
        .and_then(|v| v.split('/').next())
        .is_some_and(|root| !deepseek_request_control_declared(contract, root))
    {
        return Err(unsupported("REQUEST_CONTROL"));
    }
    let effort = |value: &Value| {
        matches!(
            value.as_str(),
            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra")
        )
    };
    let segments = target.split('/').collect::<Vec<_>>();
    let indexed = segments.get(2).is_some_and(|segment| {
        !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit())
    });
    let beta_control = indexed
        && (contract == C::ChatCompletions
            && segments.as_slice().get(1) == Some(&"messages")
            && segments.len() == 4
            && segments[3] == "prefix"
            || segments.as_slice().get(1) == Some(&"tools")
                && ((contract == C::ChatCompletions
                    && segments.len() == 5
                    && segments[3] == "function"
                    && segments[4] == "strict")
                    || (matches!(contract, C::Responses | C::AnthropicMessages)
                        && segments.len() == 4
                        && segments[3] == "strict")));
    if beta_control {
        if !value.is_boolean() {
            return Err(shape("BETA_CONTROL"));
        }
        if value == &Value::Bool(true) {
            return Err(unsupported("BETA_CONTROL"));
        }
    }
    match (contract, target) {
        (C::ChatCompletions, "/user_id")
        | (C::Responses, "/user")
        | (C::AnthropicMessages, "/metadata/user_id") => {
            if !value.as_str().is_some_and(|v| {
                !v.is_empty()
                    && v.len() <= 512
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            }) {
                return Err(shape("USER_ID"));
            }
        }
        (C::ChatCompletions, "/user") => return Err(unsupported("/user")),
        (C::AnthropicMessages, "/output_config") => {
            if !value.is_object() {
                return Err(shape("/output_config"));
            }
            if value
                .as_object()
                .unwrap()
                .keys()
                .any(|key| !matches!(key.as_str(), "effort" | "format"))
            {
                return Err(unsupported("/output_config"));
            }
        }
        (C::AnthropicMessages, "/metadata") => {
            let Some(metadata) = value.as_object() else {
                return Err(shape("/metadata"));
            };
            if metadata.keys().any(|key| key != "user_id") {
                return Err(unsupported("/metadata"));
            }
            if let Some(user) = metadata.get("user_id").filter(|v| !v.is_null()) {
                validate_deepseek_parameter_value(contract, "/metadata/user_id", user)?;
            }
        }
        (C::ChatCompletions, "/reasoning_effort")
        | (C::Responses, "/reasoning/effort")
        | (C::AnthropicMessages, "/output_config/effort") => {
            if !effort(value) {
                return Err(shape("REASONING_EFFORT"));
            }
        }
        (C::ChatCompletions | C::AnthropicMessages, "/thinking") => {
            let modes = &["enabled", "disabled"];
            if !value.is_object()
                || !value
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|v| modes.contains(&v))
            {
                return Err(shape("/thinking"));
            }
            if value.get("budget_tokens").is_some_and(|v| !v.is_null()) {
                return Err(unsupported("/thinking/budget_tokens"));
            }
            if value
                .as_object()
                .unwrap()
                .keys()
                .any(|key| !matches!(key.as_str(), "type" | "budget_tokens"))
            {
                return Err(unsupported("/thinking"));
            }
        }
        (C::ChatCompletions | C::AnthropicMessages, "/thinking/type") => {
            if !matches!(value.as_str(), Some("enabled" | "disabled")) {
                return Err(shape("/thinking/type"));
            }
        }
        (C::AnthropicMessages, "/thinking/budget_tokens") => {
            return Err(unsupported("/thinking/budget_tokens"));
        }
        (C::Responses | C::ChatCompletions, "/parallel_tool_calls") => {
            if !value.is_boolean() {
                return Err(shape("/parallel_tool_calls"));
            }
            if value == &Value::Bool(false) {
                return Err(unsupported("/parallel_tool_calls"));
            }
        }
        (C::AnthropicMessages, "/tool_choice/disable_parallel_tool_use") => {
            if !value.is_boolean() {
                return Err(shape("/tool_choice/disable_parallel_tool_use"));
            }
            if value == &Value::Bool(true) {
                return Err(unsupported("/tool_choice/disable_parallel_tool_use"));
            }
        }
        (C::ChatCompletions, "/response_format") => {
            if !value.is_object()
                || !matches!(
                    value.get("type").and_then(Value::as_str),
                    Some("text" | "json_object")
                )
            {
                return Err(unsupported("/response_format"));
            }
        }
        (C::ChatCompletions, "/response_format/type") => {
            if !matches!(value.as_str(), Some("text" | "json_object")) {
                return Err(unsupported("/response_format/type"));
            }
        }
        (C::Responses, "/store" | "/background") => {
            if value != &Value::Bool(false) {
                return Err(unsupported("STATE_CONTROL"));
            }
        }
        (C::Responses, "/previous_response_id" | "/conversation")
        | (C::Responses, "/reasoning/summary")
        | (C::AnthropicMessages, "/output_config/format") => {
            return Err(unsupported("UNSUPPORTED_GENERATION_CONTROL"));
        }
        (C::ChatCompletions, "/n") if value.as_u64() != Some(1) => return Err(unsupported("/n")),
        _ => {}
    }
    Ok(())
}

/// ClinePass owns a model namespace independent of the underlying model brand.
pub fn is_valid_clinepass_model_identifier(model: &str) -> bool {
    model.strip_prefix("cline-pass/").is_some_and(|slug| {
        !slug.is_empty()
            && slug.split('/').all(|part| !part.is_empty())
            && !slug
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
    })
}

fn validate_clinepass_parameter_value(
    target: &str,
    value: &Value,
) -> Result<(), ChannelParameterViolation> {
    use ChannelParameterRuleId as R;
    let shape = |target| ChannelParameterViolation {
        rule_id: R::ClinepassControlShape,
        target,
    };
    let unsupported = |target| ChannelParameterViolation {
        rule_id: R::ClinepassUnsupportedControl,
        target,
    };
    for field in [
        "/model",
        "/stream",
        "/reasoning_effort",
        "/parallel_tool_calls",
        "/logprobs",
        "/store",
        "/stream_options/include_usage",
    ] {
        if target
            .strip_prefix(field)
            .is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(shape("CHAT_SCALAR_CONTROL"));
        }
    }
    if value.is_null()
        && !matches!(target, "/model" | "/stream")
        && target
            .strip_prefix('/')
            .is_some_and(|field| !field.contains('/'))
    {
        return Ok(());
    }
    // Known remote state and unsupported output families cannot become native
    // extensions. Unknown same-wire extensions otherwise stay opaque.
    for field in [
        "/previous_response_id",
        "/conversation",
        "/background",
        "/audio",
        "/prediction",
    ] {
        if (target == field
            || target
                .strip_prefix(field)
                .is_some_and(|suffix| suffix.starts_with('/')))
            && !value.is_null()
        {
            return Err(unsupported("REQUEST_CONTROL"));
        }
    }
    match target {
        // The gateway's Chat stream kernel and four-target projection own one
        // assistant choice. This is a local contract, not a vendor model rule.
        "/n" if value.as_u64() != Some(1) => Err(unsupported("/n")),
        "/model"
            if !value
                .as_str()
                .is_some_and(is_valid_clinepass_model_identifier) =>
        {
            Err(shape("/model"))
        }
        "/stream" | "/parallel_tool_calls" | "/logprobs" if !value.is_boolean() => {
            Err(shape("CHAT_BOOLEAN_CONTROL"))
        }
        "/store" if *value != Value::Bool(false) && !value.is_null() => Err(unsupported("/store")),
        "/messages" | "/tools" if !value.is_array() => Err(shape("CHAT_ARRAY_CONTROL")),
        "/reasoning_effort"
            if !matches!(
                value.as_str(),
                Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max")
            ) =>
        {
            Err(shape("/reasoning_effort"))
        }
        "/stop"
            if !(value.is_string()
                || value
                    .as_array()
                    .is_some_and(|items| items.iter().all(Value::is_string))) =>
        {
            Err(shape("/stop"))
        }
        "/stream_options"
            if !value.as_object().is_some_and(|object| {
                object.get("include_usage").is_none_or(Value::is_boolean)
            }) =>
        {
            Err(shape("/stream_options"))
        }
        "/stream_options/include_usage" if !value.is_boolean() => {
            Err(shape("/stream_options/include_usage"))
        }
        "/modalities"
            if !value
                .as_array()
                .is_some_and(|values| values.as_slice() == [Value::String("text".into())]) =>
        {
            Err(unsupported("/modalities"))
        }
        "/response_format"
            if !value.as_object().is_some_and(|object| {
                matches!(
                    object.get("type").and_then(Value::as_str),
                    Some("text" | "json_object" | "json_schema")
                )
            }) =>
        {
            Err(shape("/response_format"))
        }
        _ => Ok(()),
    }
}
