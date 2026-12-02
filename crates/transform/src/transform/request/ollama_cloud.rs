use cyder_domain::channel::{
    ApiRequestContractId as Contract, ChannelParameterRuleId as Rule, ChannelParameterViolation,
    validate_ollama_cloud_request,
};

use super::*;

pub(super) fn validate_source(
    body: &Value,
    downstream: DownstreamProtocol,
    target: Contract,
) -> Result<(), TransformFailure> {
    let source = match downstream {
        DownstreamProtocol::Openai => Contract::ChatCompletions,
        DownstreamProtocol::Responses => Contract::Responses,
        DownstreamProtocol::Anthropic => Contract::AnthropicMessages,
        DownstreamProtocol::Gemini => Contract::GeminiGenerateContent,
    };
    let needs_inline_images = |contract| {
        matches!(
            contract,
            Contract::ChatCompletions | Contract::AnthropicMessages
        )
    };
    validate_ollama_cloud_request(
        source,
        body,
        needs_inline_images(source) || needs_inline_images(target),
    )
    .map_err(|violation| {
        use TransformReasonCode as Reason;
        use TransformSemanticUnit as Unit;
        let (unit, reason) = match violation.rule_id {
            Rule::OllamaCloudStructuredOutput => (
                Unit::StructuredOutput,
                Reason::StrictSchemaConstraintNotPortable,
            ),
            Rule::OllamaCloudForcedToolChoice | Rule::OllamaCloudUnsupportedTool => {
                (Unit::ToolDefinitions, Reason::UnsupportedToolDefinitions)
            }
            Rule::OllamaCloudUnsupportedToolReplay => {
                (Unit::ToolCall, Reason::UnsupportedToolRoleMessage)
            }
            Rule::OllamaCloudRemoteImage => (Unit::ImageData, Reason::UnsupportedContent),
            _ => unreachable!("Ollama Cloud request validation emits only channel rules"),
        };
        let mut failure = transform_failure(
            TransformFailureOrigin::TargetCapability,
            TransformPhase::RequestDecode,
            unit,
            reason,
            None,
        );
        failure.request_validation = Some(final_error(violation));
        failure
    })
}

pub(super) fn validate_target(
    body: &Value,
    target: Contract,
) -> Result<(), FinalRequestValidationError> {
    validate_ollama_cloud_request(target, body, target != Contract::Responses).map_err(final_error)
}

fn final_error(violation: ChannelParameterViolation) -> FinalRequestValidationError {
    let reason = match violation.rule_id {
        Rule::OllamaCloudStructuredOutput => {
            "Ollama Cloud does not accept JSON Schema output constraints"
        }
        Rule::OllamaCloudForcedToolChoice => "Ollama Cloud does not accept forced tool selection",
        Rule::OllamaCloudUnsupportedTool => "Ollama Cloud accepts ordinary function tools only",
        Rule::OllamaCloudUnsupportedToolReplay => {
            "Ollama Cloud does not accept hosted or custom tool replay"
        }
        Rule::OllamaCloudRemoteImage => "this Ollama Cloud endpoint requires inline images",
        _ => unreachable!("Ollama Cloud request validation emits only channel rules"),
    };
    FinalRequestValidationError {
        path: violation.target,
        reason,
    }
}
