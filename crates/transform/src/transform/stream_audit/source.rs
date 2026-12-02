use super::*;

pub(in crate::transform) fn validate_upstream_stream_frame(
    protocol: UpstreamProtocol,
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), SourceStreamSemanticError> {
    let value = serde_json::from_str::<Value>(raw)
        .map_err(|_| SourceStreamSemanticError::decode(TransformSemanticUnit::StreamFrame))?;
    match protocol {
        UpstreamProtocol::Openai => validate_openai_stream_frame(&value, context),
        UpstreamProtocol::Responses => validate_responses_stream_frame(&value, context),
        UpstreamProtocol::Anthropic => validate_anthropic_stream_frame(&value, context),
        UpstreamProtocol::Gemini => validate_gemini_stream_frame(&value, context),
    }
}
