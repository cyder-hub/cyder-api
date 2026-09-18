use serde_json::Value;

use super::TransformResult;
pub use super::response::{ResponseApplicationOutcome, ResponseTransformValue};
use super::{request, response};
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

pub fn finalize_request_data(
    data: Value,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
    downstream_path: &str,
) -> Value {
    request::finalize_request_data(data, upstream_protocol, channel_api, downstream_path)
}

pub fn transform_request_data(
    context: &crate::TransformContext,
    data: Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    is_stream: bool,
) -> TransformResult<Value> {
    request::transform_request_data(
        context,
        data,
        downstream_protocol,
        upstream_protocol,
        is_stream,
    )
}

pub fn validate_final_generation_request(
    data: &Value,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
) -> Result<(), request::FinalRequestValidationError> {
    request::validate_final_generation_request(data, upstream_protocol, channel_api)
}

pub fn validate_final_generation_request_for_downstream(
    data: &Value,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    channel_api: &ChannelApiIdentity,
) -> Result<(), request::FinalRequestValidationError> {
    request::validate_final_generation_request_for_downstream(
        data,
        Some(downstream_protocol),
        upstream_protocol,
        channel_api,
    )
}

pub fn transform_result(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
) -> TransformResult<(Value, Option<super::unified::UnifiedUsage>)> {
    response::transform_result(context, data, upstream_protocol, downstream_protocol)
}

pub fn transform_result_with_public_model_identity(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<(Value, Option<super::unified::UnifiedUsage>)> {
    response::transform_result_with_public_model_identity(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        public_model_identity,
    )
}

pub fn transform_result_with_usage(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
) -> TransformResult<ResponseTransformValue> {
    response::transform_result_with_usage(context, data, upstream_protocol, downstream_protocol)
}

pub fn transform_result_with_usage_and_public_model_identity(
    context: &crate::TransformContext,
    data: Value,
    upstream_protocol: UpstreamProtocol,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<ResponseTransformValue> {
    response::transform_result_with_usage_and_public_model_identity(
        context,
        data,
        upstream_protocol,
        downstream_protocol,
        public_model_identity,
    )
}

pub fn transform_result_for_channel_api(
    context: &crate::TransformContext,
    data: Value,
    channel_api: &ChannelApiIdentity,
    downstream_protocol: DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> TransformResult<ResponseTransformValue> {
    response::transform_result_for_channel_api(
        context,
        data,
        channel_api,
        downstream_protocol,
        public_model_identity,
    )
}

#[cfg(test)]
mod tests;

/// Observes original response bytes before JSON object parsing can erase duplicate usage keys.
pub fn transform_result_for_channel_api_bytes(
    context: &crate::TransformContext,
    raw: &[u8],
    channel_api: &cyder_domain::channel::ChannelApiIdentity,
    downstream_protocol: cyder_domain::enums::DownstreamProtocol,
    public_model_identity: Option<&str>,
) -> crate::TransformResult<ResponseTransformValue> {
    response::transform_result_for_channel_api_bytes(
        context,
        raw,
        channel_api,
        downstream_protocol,
        public_model_identity,
    )
}
