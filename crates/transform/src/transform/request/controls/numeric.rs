use super::*;
use cyder_domain::channel::{
    ApiRequestContractId as Contract, ChannelType, validate_channel_parameter_value,
};

/// Validate the public source contract before a target mapping can hide an
/// invalid value. Compatibility identities select only the shared wire rules;
/// this does not infer a supplier, model capacity, or instance capability.
pub(super) fn validate(protocol: DownstreamProtocol, data: &Value) -> Result<(), TransformFailure> {
    let (channel, contract, positions): (_, _, &[&str]) = match protocol {
        DownstreamProtocol::Openai => (
            ChannelType::OpenaiCompatible,
            Contract::ChatCompletions,
            &[
                "/temperature",
                "/top_p",
                "/n",
                "/max_tokens",
                "/max_completion_tokens",
            ],
        ),
        DownstreamProtocol::Responses => (
            ChannelType::ResponsesCompatible,
            Contract::Responses,
            &["/temperature", "/top_p", "/max_output_tokens"],
        ),
        DownstreamProtocol::Anthropic => (
            ChannelType::AnthropicCompatible,
            Contract::AnthropicMessages,
            &["/temperature", "/top_p", "/top_k", "/max_tokens"],
        ),
        DownstreamProtocol::Gemini => (
            ChannelType::GeminiCompatible,
            Contract::GeminiGenerateContent,
            &[
                "/generationConfig/temperature",
                "/generationConfig/topP",
                "/generationConfig/topK",
                "/generationConfig/maxOutputTokens",
            ],
        ),
    };
    for position in positions {
        if let Some(value) = data.pointer(position).filter(|value| !value.is_null()) {
            validate_channel_parameter_value(channel, contract, position, value)
                .map_err(|_| invalid_explicit_control(TransformSemanticUnit::RequestEnvelope))?;
        }
    }
    Ok(())
}
