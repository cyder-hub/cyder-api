use axum::{
    body::Bytes,
    http::{
        HeaderMap, HeaderValue, StatusCode, header::CONTENT_TYPE,
        response::Builder as HttpResponseBuilder,
    },
    response::Response,
};
use cyder_domain::request_evidence::{
    TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
    TransformReasonCode, TransformSemanticUnit,
};
use serde_json::Value;

use {
    crate::service::upstream_response::normalize_content_type,
    cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol},
    cyder_transform::{
        TransformContext, TransformDiagnosticCollector, TransformDiagnosticFact, TransformFailure,
        TransformOutcomeSummary, TransformSafeSummary, transform_failure,
        transform_result_with_usage_and_public_model_identity,
    },
};

pub(super) fn response_content_type(headers: &HeaderMap) -> Option<String> {
    normalize_content_type(headers).map(|content_type| content_type.value)
}

pub(super) fn build_response_builder(
    status_code: StatusCode,
    response_headers: &HeaderMap,
) -> HttpResponseBuilder {
    let mut response_builder = Response::builder().status(status_code);
    for (name, value) in build_response_headers(response_headers) {
        if let Some(name) = name {
            response_builder = response_builder.header(name, value);
        }
    }
    response_builder
}

pub(super) fn build_response_headers(response_headers: &HeaderMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Some(content_type) = response_content_type(response_headers) {
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&content_type)
                .expect("normalized content type must be a valid header value"),
        );
    }
    headers
}

pub(super) fn process_success_response_body_for_channel_api(
    transform_context: &TransformContext,
    body: &Bytes,
    downstream_protocol: DownstreamProtocol,
    channel_api: &cyder_domain::channel::ChannelApiIdentity,
    public_model_identity: Option<&str>,
) -> Result<
    (
        Bytes,
        cyder_transform::ResponseApplicationOutcome,
        TransformOutcomeSummary,
    ),
    TransformFailure,
> {
    if !matches!(
        channel_api.channel_type,
        cyder_domain::channel::ChannelType::Deepseek
            | cyder_domain::channel::ChannelType::Clinepass
            | cyder_domain::channel::ChannelType::Cliproxyapi
            | cyder_domain::channel::ChannelType::Siliconflow
            | cyder_domain::channel::ChannelType::Openrouter
            | cyder_domain::channel::ChannelType::OpencodeZen
            | cyder_domain::channel::ChannelType::OpencodeGo
            | cyder_domain::channel::ChannelType::CommandCode
            | cyder_domain::channel::ChannelType::OllamaCloud
    ) {
        let protocol = cyder_transform::wire_usage::WireUsageProfile::for_channel_api(channel_api)
            .expect("materialized generation API has a validated usage profile")
            .protocol();
        return process_success_response_body_with_public_model_identity(
            transform_context,
            body,
            downstream_protocol,
            protocol,
            public_model_identity,
        );
    }
    let output = cyder_transform::transform_result_for_channel_api_bytes(
        transform_context,
        body,
        channel_api,
        downstream_protocol,
        public_model_identity,
    )?;
    let bytes = if serde_json::from_slice::<Value>(body)
        .is_ok_and(|original| original == output.value.value)
    {
        body.clone()
    } else {
        Bytes::from(
            serde_json::to_vec(&output.value.value)
                .expect("serde_json::Value serialization is structurally infallible"),
        )
    };
    Ok((bytes, output.value.application_outcome, output.summary))
}

#[cfg(test)]
pub(crate) fn process_success_response_body(
    transform_context: &TransformContext,
    decompressed_body: &Bytes,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> Result<
    (
        Bytes,
        cyder_transform::ResponseApplicationOutcome,
        TransformOutcomeSummary,
    ),
    TransformFailure,
> {
    process_success_response_body_with_public_model_identity(
        transform_context,
        decompressed_body,
        downstream_protocol,
        upstream_protocol,
        None,
    )
}

pub(crate) fn process_success_response_body_with_public_model_identity(
    transform_context: &TransformContext,
    decompressed_body: &Bytes,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    public_model_identity: Option<&str>,
) -> Result<
    (
        Bytes,
        cyder_transform::ResponseApplicationOutcome,
        TransformOutcomeSummary,
    ),
    TransformFailure,
> {
    match serde_json::from_slice::<Value>(decompressed_body) {
        Ok(original_value) => {
            let output = transform_result_with_usage_and_public_model_identity(
                transform_context,
                original_value.clone(),
                upstream_protocol,
                downstream_protocol,
                public_model_identity,
            )?;

            let same_wire = matches!(
                (upstream_protocol, downstream_protocol),
                (UpstreamProtocol::Openai, DownstreamProtocol::Openai)
                    | (UpstreamProtocol::Responses, DownstreamProtocol::Responses)
                    | (UpstreamProtocol::Anthropic, DownstreamProtocol::Anthropic)
                    | (UpstreamProtocol::Gemini, DownstreamProtocol::Gemini)
            );
            let body_bytes = if same_wire && output.value.value == original_value {
                decompressed_body.clone()
            } else {
                Bytes::from(
                    serde_json::to_vec(&output.value.value)
                        .expect("serde_json::Value serialization is structurally infallible"),
                )
            };
            Ok((body_bytes, output.value.application_outcome, output.summary))
        }
        Err(_)
            if cyder_transform::protocols_share_wire_format(
                downstream_protocol,
                upstream_protocol,
            ) =>
        {
            let mut collector = TransformDiagnosticCollector::default();
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome: TransformOutcomeKind::ObservationDegraded,
                action: TransformAction::PassThrough,
                reason_code: TransformReasonCode::ObservationParseFailed,
                safe_summary: Some(TransformSafeSummary::from_bytes(decompressed_body)),
            });
            Ok((
                decompressed_body.clone(),
                if upstream_protocol == UpstreamProtocol::Gemini {
                    cyder_transform::ResponseApplicationOutcome::Indeterminate
                } else {
                    cyder_transform::ResponseApplicationOutcome::Success
                },
                collector.into_summary(),
            ))
        }
        Err(_) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SourceDecodeFailed,
            Some(TransformSafeSummary::from_bytes(decompressed_body)),
        )),
    }
}

#[cfg(test)]
mod tests;
