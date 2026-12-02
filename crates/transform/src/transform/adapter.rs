use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::audit::{
    audit_target_request, audit_target_response, normalize_portable_tool_request,
    validate_downstream_request, validate_upstream_response,
};
use super::diagnostics::{
    absorb_captured_transform_summary, capture_transform_diagnostics,
    record_captured_transform_fact, transform_failure, transform_success,
};
use super::providers::{anthropic, gemini, openai, responses};
use super::stream::StreamTransformContext;
use super::stream_audit::{
    SourceStreamSemanticError, audit_target_legacy_chunk, audit_target_stream_events,
    validate_anthropic_stream_event, validate_openai_stream_chunk, validate_responses_stream_chunk,
    validate_upstream_stream_frame,
};
use super::unified::{
    UnifiedChunkResponse, UnifiedRequest, UnifiedResponse, UnifiedStreamEvent,
    meaningful_output_from_legacy_chunk, meaningful_output_from_stream_events,
};
use super::{
    TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
    TransformReasonCode, TransformResult, TransformSafeSummary, TransformSemanticUnit,
};
use crate::{SseEvent, TransformContext};
use cyder_domain::channel::ChannelApiIdentity;
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

pub(in crate::transform) type RequestDecodeFn =
    fn(Value, &TransformContext) -> TransformResult<UnifiedRequest>;
pub(in crate::transform) type RequestEncodeFn =
    fn(UnifiedRequest, &TransformContext) -> TransformResult<Value>;
pub(in crate::transform) type ResponseDecodeFn =
    fn(Value, &TransformContext) -> TransformResult<UnifiedResponse>;
pub(in crate::transform) type ResponseEncodeFn =
    fn(UnifiedResponse, &TransformContext) -> TransformResult<Value>;
pub(in crate::transform) type SourceStreamDecodeFn =
    fn(&str, &mut StreamTransformContext<'_>) -> TransformResult<DecodedSourceStreamFrame>;
pub(in crate::transform) type TargetStreamEventsEncodeFn =
    fn(Vec<UnifiedStreamEvent>, &mut StreamTransformContext<'_>) -> TransformResult<Vec<SseEvent>>;
pub(in crate::transform) type TargetLegacyChunkEncodeFn =
    fn(UnifiedChunkResponse, &mut StreamTransformContext<'_>) -> TransformResult<Vec<SseEvent>>;
pub(in crate::transform) type RequestFinalizeFn = fn(Value, &ChannelApiIdentity, &str) -> Value;

#[derive(Clone, Copy)]
pub(in crate::transform) struct DownstreamRequestCodec {
    pub(in crate::transform) decode: RequestDecodeFn,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct UpstreamRequestCodec {
    pub(in crate::transform) encode: RequestEncodeFn,
    pub(in crate::transform) finalize: Option<RequestFinalizeFn>,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct DownstreamResponseCodec {
    pub(in crate::transform) encode: ResponseEncodeFn,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct UpstreamResponseCodec {
    pub(in crate::transform) decode: ResponseDecodeFn,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct DownstreamStreamCodec {
    pub(in crate::transform) encode_events: TargetStreamEventsEncodeFn,
    pub(in crate::transform) encode_legacy_chunk: TargetLegacyChunkEncodeFn,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct UpstreamStreamCodec {
    pub(in crate::transform) decode_source: SourceStreamDecodeFn,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct DownstreamAdapter {
    #[cfg(test)]
    pub(in crate::transform) protocol: DownstreamProtocol,
    #[cfg(test)]
    pub(in crate::transform) name: &'static str,
    pub(in crate::transform) request: DownstreamRequestCodec,
    pub(in crate::transform) response: DownstreamResponseCodec,
    pub(in crate::transform) stream: DownstreamStreamCodec,
}

#[derive(Clone, Copy)]
pub(in crate::transform) struct UpstreamAdapter {
    #[cfg(test)]
    pub(in crate::transform) protocol: UpstreamProtocol,
    #[cfg(test)]
    pub(in crate::transform) name: &'static str,
    pub(in crate::transform) request: UpstreamRequestCodec,
    pub(in crate::transform) response: UpstreamResponseCodec,
    pub(in crate::transform) stream: UpstreamStreamCodec,
}

pub(in crate::transform) enum DecodedSourceStreamFrame {
    NativeSemantic { meaningful_output: bool },
    Events(Vec<UnifiedStreamEvent>),
    LegacyChunk(UnifiedChunkResponse),
}

impl DecodedSourceStreamFrame {
    pub(in crate::transform) fn meaningful_output_observed(&self) -> bool {
        match self {
            Self::NativeSemantic { meaningful_output } => *meaningful_output,
            Self::Events(events) => meaningful_output_from_stream_events(events),
            Self::LegacyChunk(chunk) => meaningful_output_from_legacy_chunk(chunk),
        }
    }
}

pub(in crate::transform) fn noop_finalize_request(
    data: Value,
    _channel_api: &ChannelApiIdentity,
    _downstream_path: &str,
) -> Value {
    data
}

fn finalize_openai_request(
    data: Value,
    _channel_api: &ChannelApiIdentity,
    _downstream_path: &str,
) -> Value {
    data
}

fn finalize_responses_request(
    data: Value,
    _channel_api: &ChannelApiIdentity,
    _downstream_path: &str,
) -> Value {
    // The request-contract kernel supplies store=false before Patch. Readonly
    // final validation rejects stateful overrides/removal; finalization must
    // never normalize away that explicit conflict or invent an untracked value.
    data
}

fn decode_json<T, U>(
    data: Value,
    origin: TransformFailureOrigin,
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
) -> TransformResult<U>
where
    T: DeserializeOwned,
    U: From<T>,
{
    let safe_summary = TransformSafeSummary::from_json(&data);
    match serde_json::from_value::<T>(data) {
        Ok(value) => Ok(transform_success(
            value.into(),
            phase,
            semantic_unit,
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        )),
        Err(_) => Err(transform_failure(
            origin,
            phase,
            semantic_unit,
            if matches!(origin, TransformFailureOrigin::DownstreamInput) {
                TransformReasonCode::InvalidProtocolShape
            } else {
                TransformReasonCode::SourceDecodeFailed
            },
            Some(safe_summary),
        )),
    }
}

fn encode_json<T: Serialize>(
    value: T,
    phase: TransformPhase,
    semantic_unit: TransformSemanticUnit,
) -> TransformResult<Value> {
    match serde_json::to_value(value) {
        Ok(value) => Ok(transform_success(
            value,
            phase,
            semantic_unit,
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        )),
        Err(_) => Err(transform_failure(
            TransformFailureOrigin::TargetEncoding,
            phase,
            semantic_unit,
            TransformReasonCode::TargetEncodeFailed,
            None,
        )),
    }
}

fn decode_openai_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Openai, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    validate_request_source(DownstreamProtocol::Openai, &data)?;
    decode_json::<openai::OpenAiRequestPayload, _>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

pub(in crate::transform) fn decode_deepseek_openai_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Openai, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    super::audit::validate_deepseek_request(DownstreamProtocol::Openai, &data)
        .map_err(|error| source_request_failure(error, &data))?;
    let payload = serde_json::from_value::<openai::OpenAiRequestPayload>(data).map_err(|_| {
        transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::InvalidProtocolShape,
            None,
        )
    })?;
    Ok(transform_success(
        payload.into_deepseek_unified(),
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
        TransformOutcomeKind::Lossless,
        TransformAction::Send,
        TransformReasonCode::LosslessConversion,
    ))
}

fn validate_target_request_before_encode(
    target: UpstreamProtocol,
    unified: &UnifiedRequest,
) -> Result<(), super::TransformFailure> {
    validate_target_request_before_encode_profile(target, unified, false)
}

fn validate_target_request_before_encode_profile(
    target: UpstreamProtocol,
    unified: &UnifiedRequest,
    deepseek_chat: bool,
) -> Result<(), super::TransformFailure> {
    let ((), summary) = capture_transform_diagnostics(|| {
        if deepseek_chat {
            super::audit::audit_deepseek_chat_request(unified);
        } else {
            audit_target_request(target, unified);
        }
    });
    if let Some(fact) = summary.control_fact() {
        return Err(super::TransformFailure {
            request_validation: None,
            origin: TransformFailureOrigin::TargetCapability,
            phase: fact.phase,
            semantic_unit: fact.semantic_unit,
            reason_code: fact.reason_code,
            summary,
        });
    }
    absorb_captured_transform_summary(summary);
    Ok(())
}

fn encode_openai_request(
    unified: UnifiedRequest,
    _context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Openai, &unified)?;
    encode_json(
        openai::OpenAiRequestPayload::from(unified),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

pub(in crate::transform) fn encode_deepseek_chat_request(
    unified: UnifiedRequest,
    _context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode_profile(UpstreamProtocol::Openai, &unified, true)?;
    encode_json(
        openai::OpenAiRequestPayload::from_deepseek_unified(unified),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn decode_gemini_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Gemini, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    validate_request_source(DownstreamProtocol::Gemini, &data)?;
    decode_json::<gemini::GeminiRequestPayload, _>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn encode_gemini_request(
    unified: UnifiedRequest,
    _context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Gemini, &unified)?;
    encode_json(
        gemini::GeminiRequestPayload::from(unified),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn decode_anthropic_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Anthropic, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    validate_request_source(DownstreamProtocol::Anthropic, &data)?;
    decode_json::<anthropic::AnthropicRequestPayload, _>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

pub(in crate::transform) fn decode_plain_thought_anthropic_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Anthropic, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    super::audit::validate_plain_thought_anthropic_request(&data)
        .map_err(|error| source_request_failure(error, &data))?;
    decode_json::<anthropic::AnthropicRequestPayload, _>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn encode_anthropic_request(
    unified: UnifiedRequest,
    _context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Anthropic, &unified)?;
    encode_json(
        anthropic::AnthropicRequestPayload::from(unified),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

pub(in crate::transform) fn encode_deepseek_messages_request(
    unified: UnifiedRequest,
    _context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Anthropic, &unified)?;
    encode_json(
        anthropic::AnthropicRequestPayload::from_deepseek_unified(unified),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn decode_responses_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    normalize_portable_tool_request(DownstreamProtocol::Responses, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    validate_request_source(DownstreamProtocol::Responses, &data)?;
    decode_json::<responses::ResponsesRequestPayload, _>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn encode_responses_request(
    unified: UnifiedRequest,
    context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Responses, &unified)?;
    encode_json(
        responses::responses_request_from_unified(unified, context),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

pub(in crate::transform) fn decode_deepseek_responses_request(
    mut data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedRequest> {
    if data.get("input").is_none() && data.get("instructions").is_some_and(Value::is_string) {
        // Materialize an empty codec history without inventing user content.
        data["input"] = Value::Array(Vec::new());
    }
    normalize_portable_tool_request(DownstreamProtocol::Responses, &mut data)
        .map_err(|error| source_request_failure(error, &data))?;
    super::audit::validate_deepseek_request(DownstreamProtocol::Responses, &data)
        .map_err(|error| source_request_failure(error, &data))?;
    let mut decoded = decode_json::<responses::ResponsesRequestPayload, UnifiedRequest>(
        data,
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        TransformSemanticUnit::RequestEnvelope,
    )?;
    responses::normalize_deepseek_tool_images(&mut decoded.value)?;
    Ok(decoded)
}

pub(in crate::transform) fn encode_deepseek_responses_request(
    unified: UnifiedRequest,
    context: &TransformContext,
) -> TransformResult<Value> {
    validate_target_request_before_encode(UpstreamProtocol::Responses, &unified)?;
    encode_json(
        responses::deepseek_responses_request_from_unified(unified, context),
        TransformPhase::RequestEncode,
        TransformSemanticUnit::RequestEnvelope,
    )
}

fn decode_openai_response(
    data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedResponse> {
    validate_response_source(UpstreamProtocol::Openai, &data)?;
    decode_json::<openai::OpenAiResponse, _>(
        data,
        TransformFailureOrigin::UpstreamPayload,
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn encode_openai_response(
    unified: UnifiedResponse,
    _context: &TransformContext,
) -> TransformResult<Value> {
    audit_target_response(DownstreamProtocol::Openai, &unified);
    if unified.choices.iter().any(|choice| {
        choice.logprobs.as_ref().is_some_and(|logprobs| {
            serde_json::from_value::<openai::OpenAiLogProbs>(logprobs.clone()).is_err()
        })
    }) {
        return Err(transform_failure(
            TransformFailureOrigin::TargetEncoding,
            TransformPhase::ResponseEncode,
            TransformSemanticUnit::Metadata,
            TransformReasonCode::TargetEncodeFailed,
            None,
        ));
    }
    encode_json(
        openai::OpenAiResponse::from(unified),
        TransformPhase::ResponseEncode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn decode_gemini_response(
    data: Value,
    context: &TransformContext,
) -> TransformResult<UnifiedResponse> {
    validate_response_source(UpstreamProtocol::Gemini, &data)?;
    let safe_summary = TransformSafeSummary::from_json(&data);
    let response = serde_json::from_value::<gemini::GeminiResponse>(data).map_err(|_| {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SourceDecodeFailed,
            Some(safe_summary),
        )
    })?;
    Ok(transform_success(
        gemini::gemini_response_to_unified(response, context),
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
        TransformOutcomeKind::Lossless,
        TransformAction::Send,
        TransformReasonCode::LosslessConversion,
    ))
}

fn encode_gemini_response(
    unified: UnifiedResponse,
    _context: &TransformContext,
) -> TransformResult<Value> {
    audit_target_response(DownstreamProtocol::Gemini, &unified);
    if unified
        .usage
        .as_ref()
        .is_some_and(|usage| gemini::unified_usage_to_gemini(usage).is_none())
    {
        record_captured_transform_fact(super::TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::ResponseEncode,
            semantic_unit: TransformSemanticUnit::Usage,
            outcome: TransformOutcomeKind::ObservationDegraded,
            action: TransformAction::Drop,
            reason_code: TransformReasonCode::UpstreamUsageMissing,
            safe_summary: None,
        });
    }
    encode_json(
        gemini::GeminiResponse::from(unified),
        TransformPhase::ResponseEncode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn decode_anthropic_response(
    data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedResponse> {
    validate_response_source(UpstreamProtocol::Anthropic, &data)?;
    let safe_summary = TransformSafeSummary::from_json(&data);
    let response = serde_json::from_value::<anthropic::AnthropicResponse>(data).map_err(|_| {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::SourceDecodeFailed,
            Some(safe_summary.clone()),
        )
    })?;
    Ok(transform_success(
        response.into(),
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
        TransformOutcomeKind::Lossless,
        TransformAction::Send,
        TransformReasonCode::LosslessConversion,
    ))
}

fn encode_anthropic_response(
    unified: UnifiedResponse,
    _context: &TransformContext,
) -> TransformResult<Value> {
    audit_target_response(DownstreamProtocol::Anthropic, &unified);
    if unified
        .usage
        .as_ref()
        .is_some_and(|usage| anthropic::anthropic_usage_from_unified(usage).is_none())
    {
        record_captured_transform_fact(super::TransformDiagnosticFact {
            sequence: 0,
            phase: TransformPhase::ResponseEncode,
            semantic_unit: TransformSemanticUnit::Usage,
            outcome: TransformOutcomeKind::ObservationDegraded,
            action: TransformAction::Drop,
            reason_code: TransformReasonCode::UpstreamUsageMissing,
            safe_summary: None,
        });
    }
    encode_json(
        anthropic::AnthropicResponse::from(unified),
        TransformPhase::ResponseEncode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn decode_responses_response(
    data: Value,
    _context: &TransformContext,
) -> TransformResult<UnifiedResponse> {
    validate_response_source(UpstreamProtocol::Responses, &data)?;
    decode_json::<responses::ResponsesResponse, _>(
        data,
        TransformFailureOrigin::UpstreamPayload,
        TransformPhase::ResponseDecode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn encode_responses_response(
    unified: UnifiedResponse,
    context: &TransformContext,
) -> TransformResult<Value> {
    audit_target_response(DownstreamProtocol::Responses, &unified);
    encode_json(
        responses::responses_response_from_unified(unified, context),
        TransformPhase::ResponseEncode,
        TransformSemanticUnit::ResponseEnvelope,
    )
}

fn validate_request_source(protocol: DownstreamProtocol, data: &Value) -> TransformResult<()> {
    match validate_downstream_request(protocol, data) {
        Ok(()) => Ok(transform_success(
            (),
            TransformPhase::RequestDecode,
            TransformSemanticUnit::RequestEnvelope,
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        )),
        Err(error) => Err(transform_failure(
            TransformFailureOrigin::DownstreamInput,
            TransformPhase::RequestDecode,
            error.semantic_unit,
            error.reason_code,
            Some(TransformSafeSummary::from_json(data)),
        )),
    }
}

fn source_request_failure(
    error: super::audit::SourceSemanticError,
    data: &Value,
) -> super::TransformFailure {
    transform_failure(
        TransformFailureOrigin::DownstreamInput,
        TransformPhase::RequestDecode,
        error.semantic_unit,
        error.reason_code,
        Some(TransformSafeSummary::from_json(data)),
    )
}

fn validate_response_source(protocol: UpstreamProtocol, data: &Value) -> TransformResult<()> {
    match validate_upstream_response(protocol, data) {
        Ok(()) => Ok(transform_success(
            (),
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        )),
        Err(error) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            error.semantic_unit,
            if error.reason_code == TransformReasonCode::InvalidProtocolShape {
                TransformReasonCode::SourceDecodeFailed
            } else {
                error.reason_code
            },
            Some(TransformSafeSummary::from_json(data)),
        )),
    }
}

fn decode_openai_stream_frame(
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<DecodedSourceStreamFrame> {
    let chunk = match decode_stream_payload::<openai::OpenAiChunkResponse>(raw) {
        Ok(chunk) => chunk,
        Err(decode_failure) => {
            if let Err(semantic_failure) =
                validate_stream_source(UpstreamProtocol::Openai, raw, context)
            {
                return Err(semantic_failure);
            }
            return Err(decode_failure);
        }
    };
    validate_typed_stream_source(raw, validate_openai_stream_chunk(&chunk, context))?;
    Ok(stream_decode_success(DecodedSourceStreamFrame::Events(
        openai::openai_chunk_to_unified_stream_events_with_state(chunk, context),
    )))
}

fn decode_gemini_stream_frame(
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<DecodedSourceStreamFrame> {
    validate_stream_source(UpstreamProtocol::Gemini, raw, context)?;
    let value = serde_json::from_str::<Value>(raw)
        .expect("Gemini stream JSON must parse after source validation");
    let application_failed = value.get("error").is_some()
        || gemini::classify_gemini_terminal(&value).kind
            == gemini::GeminiTerminalKind::ApplicationFailure;
    if application_failed {
        return Ok(stream_decode_success(DecodedSourceStreamFrame::Events(
            vec![UnifiedStreamEvent::Error { error: Value::Null }],
        )));
    }
    decode_stream_result(
        raw,
        serde_json::from_str::<gemini::GeminiChunkResponse>(raw)
            .map(|chunk| gemini::gemini_chunk_to_unified(chunk, context.transform_context()))
            .map(DecodedSourceStreamFrame::LegacyChunk),
    )
}

fn decode_anthropic_stream_frame(
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<DecodedSourceStreamFrame> {
    let event = match decode_stream_payload::<anthropic::AnthropicEvent>(raw) {
        Ok(event) => event,
        Err(decode_failure) => {
            if let Err(semantic_failure) =
                validate_stream_source(UpstreamProtocol::Anthropic, raw, context)
            {
                return Err(semantic_failure);
            }
            return Err(decode_failure);
        }
    };
    validate_typed_stream_source(raw, validate_anthropic_stream_event(&event, context))?;
    Ok(stream_decode_success(DecodedSourceStreamFrame::Events(
        anthropic::anthropic_event_to_unified_stream_events_with_state(
            event,
            context.anthropic_session_mut(),
        ),
    )))
}

fn decode_responses_stream_frame(
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<DecodedSourceStreamFrame> {
    let chunk = decode_stream_payload::<responses::ResponsesChunkResponse>(raw)?;
    validate_typed_stream_source(raw, validate_responses_stream_chunk(&chunk, context))?;
    Ok(stream_decode_success(DecodedSourceStreamFrame::Events(
        responses::responses_chunk_to_unified_stream_events(chunk),
    )))
}

fn validate_typed_stream_source(
    raw: &str,
    result: Result<(), SourceStreamSemanticError>,
) -> Result<(), super::TransformFailure> {
    match result {
        Ok(()) => Ok(()),
        Err(error) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::StreamDecode,
            error.semantic_unit,
            error.reason_code,
            Some(TransformSafeSummary::from_bytes(raw.as_bytes())),
        )),
    }
}

fn validate_stream_source(
    protocol: UpstreamProtocol,
    raw: &str,
    context: &mut StreamTransformContext<'_>,
) -> Result<(), super::TransformFailure> {
    match validate_upstream_stream_frame(protocol, raw, context) {
        Ok(()) => Ok(()),
        Err(error) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::StreamDecode,
            error.semantic_unit,
            error.reason_code,
            Some(TransformSafeSummary::from_bytes(raw.as_bytes())),
        )),
    }
}

fn decode_stream_result(
    raw: &str,
    result: Result<DecodedSourceStreamFrame, serde_json::Error>,
) -> TransformResult<DecodedSourceStreamFrame> {
    match result {
        Ok(value) => Ok(transform_success(
            value,
            TransformPhase::StreamDecode,
            TransformSemanticUnit::StreamFrame,
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        )),
        Err(_) => Err(transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::StreamDecode,
            TransformSemanticUnit::StreamFrame,
            TransformReasonCode::SourceDecodeFailed,
            Some(TransformSafeSummary::from_bytes(raw.as_bytes())),
        )),
    }
}

fn decode_stream_payload<T: DeserializeOwned>(raw: &str) -> Result<T, super::TransformFailure> {
    serde_json::from_str(raw).map_err(|_| {
        transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::StreamDecode,
            TransformSemanticUnit::StreamFrame,
            TransformReasonCode::SourceDecodeFailed,
            Some(TransformSafeSummary::from_bytes(raw.as_bytes())),
        )
    })
}

fn stream_decode_success(
    value: DecodedSourceStreamFrame,
) -> super::TransformSuccess<DecodedSourceStreamFrame> {
    transform_success(
        value,
        TransformPhase::StreamDecode,
        TransformSemanticUnit::StreamFrame,
        TransformOutcomeKind::Lossless,
        TransformAction::Send,
        TransformReasonCode::LosslessConversion,
    )
}

fn encode_stream_result(
    result: Result<Option<Vec<SseEvent>>, serde_json::Error>,
) -> TransformResult<Vec<SseEvent>> {
    let result = result.map_err(|_| {
        transform_failure(
            TransformFailureOrigin::TargetEncoding,
            TransformPhase::StreamEncode,
            TransformSemanticUnit::StreamFrame,
            TransformReasonCode::TargetSerializeFailed,
            None,
        )
    })?;
    let (events, action, reason_code) = match result {
        Some(events) => (
            events,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        ),
        None => (
            Vec::new(),
            TransformAction::Drop,
            TransformReasonCode::NoSemanticOutput,
        ),
    };
    Ok(transform_success(
        events,
        TransformPhase::StreamEncode,
        TransformSemanticUnit::StreamFrame,
        TransformOutcomeKind::Lossless,
        action,
        reason_code,
    ))
}

fn encode_openai_stream_events(
    mut stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    drop_cross_wire_anthropic_signatures(&mut stream_events);
    audit_target_stream_events(DownstreamProtocol::Openai, &stream_events, context);
    encode_stream_result(
        openai::try_transform_unified_stream_events_to_openai_events(stream_events, context),
    )
}

fn encode_openai_legacy_chunk(
    mut unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    audit_target_legacy_chunk(DownstreamProtocol::Openai, &unified_chunk);
    if unified_chunk.model.as_deref().is_none_or(str::is_empty) {
        unified_chunk.model = Some(context.get_or_default_stream_model());
    }
    encode_stream_result(openai::try_transform_unified_chunk_to_openai_events(
        unified_chunk,
        context,
    ))
}

fn encode_gemini_stream_events(
    mut stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    drop_cross_wire_anthropic_signatures(&mut stream_events);
    audit_target_stream_events(DownstreamProtocol::Gemini, &stream_events, context);
    encode_stream_result(
        gemini::try_transform_unified_stream_events_to_gemini_events(stream_events, context),
    )
}

fn encode_gemini_legacy_chunk(
    unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    audit_target_legacy_chunk(DownstreamProtocol::Gemini, &unified_chunk);
    encode_stream_result(gemini::try_transform_unified_chunk_to_gemini_events(
        unified_chunk,
        context,
    ))
}

fn encode_anthropic_stream_events(
    stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    audit_target_stream_events(DownstreamProtocol::Anthropic, &stream_events, context);
    encode_stream_result(
        anthropic::try_transform_unified_stream_events_to_anthropic_events(stream_events, context),
    )
}

fn encode_anthropic_legacy_chunk(
    unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    audit_target_legacy_chunk(DownstreamProtocol::Anthropic, &unified_chunk);
    encode_stream_result(anthropic::try_transform_unified_chunk_to_anthropic_events(
        unified_chunk,
        context,
    ))
}

fn encode_responses_stream_events(
    mut stream_events: Vec<UnifiedStreamEvent>,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    drop_cross_wire_anthropic_signatures(&mut stream_events);
    audit_target_stream_events(DownstreamProtocol::Responses, &stream_events, context);
    encode_stream_result(
        responses::try_transform_unified_stream_events_to_responses_events(stream_events, context),
    )
}

fn drop_cross_wire_anthropic_signatures(events: &mut Vec<UnifiedStreamEvent>) {
    events.retain(|event| {
        let is_signature = matches!(event, UnifiedStreamEvent::BlobDelta { data, .. }
            if data.get("provider").and_then(Value::as_str) == Some("anthropic")
                && data.get("type").and_then(Value::as_str) == Some("signature_delta"));
        if is_signature {
            record_captured_transform_fact(super::TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::StreamEncode,
                semantic_unit: TransformSemanticUnit::ReasoningContent,
                outcome: TransformOutcomeKind::ControlledLossMinor,
                action: TransformAction::Drop,
                reason_code: TransformReasonCode::UnsupportedReasoning,
                safe_summary: None,
            });
        }
        !is_signature
    });
}

fn encode_responses_legacy_chunk(
    unified_chunk: UnifiedChunkResponse,
    context: &mut StreamTransformContext<'_>,
) -> TransformResult<Vec<SseEvent>> {
    audit_target_legacy_chunk(DownstreamProtocol::Responses, &unified_chunk);
    encode_stream_result(responses::try_transform_unified_chunk_to_responses_events(
        unified_chunk,
        context,
    ))
}

const OPENAI_DOWNSTREAM_ADAPTER: DownstreamAdapter = DownstreamAdapter {
    #[cfg(test)]
    protocol: DownstreamProtocol::Openai,
    #[cfg(test)]
    name: "openai",
    request: DownstreamRequestCodec {
        decode: decode_openai_request,
    },
    response: DownstreamResponseCodec {
        encode: encode_openai_response,
    },
    stream: DownstreamStreamCodec {
        encode_events: encode_openai_stream_events,
        encode_legacy_chunk: encode_openai_legacy_chunk,
    },
};

const GEMINI_DOWNSTREAM_ADAPTER: DownstreamAdapter = DownstreamAdapter {
    #[cfg(test)]
    protocol: DownstreamProtocol::Gemini,
    #[cfg(test)]
    name: "gemini",
    request: DownstreamRequestCodec {
        decode: decode_gemini_request,
    },
    response: DownstreamResponseCodec {
        encode: encode_gemini_response,
    },
    stream: DownstreamStreamCodec {
        encode_events: encode_gemini_stream_events,
        encode_legacy_chunk: encode_gemini_legacy_chunk,
    },
};

const ANTHROPIC_DOWNSTREAM_ADAPTER: DownstreamAdapter = DownstreamAdapter {
    #[cfg(test)]
    protocol: DownstreamProtocol::Anthropic,
    #[cfg(test)]
    name: "anthropic",
    request: DownstreamRequestCodec {
        decode: decode_anthropic_request,
    },
    response: DownstreamResponseCodec {
        encode: encode_anthropic_response,
    },
    stream: DownstreamStreamCodec {
        encode_events: encode_anthropic_stream_events,
        encode_legacy_chunk: encode_anthropic_legacy_chunk,
    },
};

const RESPONSES_DOWNSTREAM_ADAPTER: DownstreamAdapter = DownstreamAdapter {
    #[cfg(test)]
    protocol: DownstreamProtocol::Responses,
    #[cfg(test)]
    name: "responses",
    request: DownstreamRequestCodec {
        decode: decode_responses_request,
    },
    response: DownstreamResponseCodec {
        encode: encode_responses_response,
    },
    stream: DownstreamStreamCodec {
        encode_events: encode_responses_stream_events,
        encode_legacy_chunk: encode_responses_legacy_chunk,
    },
};

const OPENAI_UPSTREAM_ADAPTER: UpstreamAdapter = UpstreamAdapter {
    #[cfg(test)]
    protocol: UpstreamProtocol::Openai,
    #[cfg(test)]
    name: "openai",
    request: UpstreamRequestCodec {
        encode: encode_openai_request,
        finalize: Some(finalize_openai_request),
    },
    response: UpstreamResponseCodec {
        decode: decode_openai_response,
    },
    stream: UpstreamStreamCodec {
        decode_source: decode_openai_stream_frame,
    },
};

const GEMINI_UPSTREAM_ADAPTER: UpstreamAdapter = UpstreamAdapter {
    #[cfg(test)]
    protocol: UpstreamProtocol::Gemini,
    #[cfg(test)]
    name: "gemini",
    request: UpstreamRequestCodec {
        encode: encode_gemini_request,
        finalize: Some(noop_finalize_request),
    },
    response: UpstreamResponseCodec {
        decode: decode_gemini_response,
    },
    stream: UpstreamStreamCodec {
        decode_source: decode_gemini_stream_frame,
    },
};

const ANTHROPIC_UPSTREAM_ADAPTER: UpstreamAdapter = UpstreamAdapter {
    #[cfg(test)]
    protocol: UpstreamProtocol::Anthropic,
    #[cfg(test)]
    name: "anthropic",
    request: UpstreamRequestCodec {
        encode: encode_anthropic_request,
        finalize: Some(noop_finalize_request),
    },
    response: UpstreamResponseCodec {
        decode: decode_anthropic_response,
    },
    stream: UpstreamStreamCodec {
        decode_source: decode_anthropic_stream_frame,
    },
};

const RESPONSES_UPSTREAM_ADAPTER: UpstreamAdapter = UpstreamAdapter {
    #[cfg(test)]
    protocol: UpstreamProtocol::Responses,
    #[cfg(test)]
    name: "responses",
    request: UpstreamRequestCodec {
        encode: encode_responses_request,
        finalize: Some(finalize_responses_request),
    },
    response: UpstreamResponseCodec {
        decode: decode_responses_response,
    },
    stream: UpstreamStreamCodec {
        decode_source: decode_responses_stream_frame,
    },
};

pub(in crate::transform) fn downstream_adapter_for(
    protocol: DownstreamProtocol,
) -> &'static DownstreamAdapter {
    match protocol {
        DownstreamProtocol::Openai => &OPENAI_DOWNSTREAM_ADAPTER,
        DownstreamProtocol::Gemini => &GEMINI_DOWNSTREAM_ADAPTER,
        DownstreamProtocol::Anthropic => &ANTHROPIC_DOWNSTREAM_ADAPTER,
        DownstreamProtocol::Responses => &RESPONSES_DOWNSTREAM_ADAPTER,
    }
}

pub(in crate::transform) fn upstream_adapter_for(
    protocol: UpstreamProtocol,
) -> &'static UpstreamAdapter {
    match protocol {
        UpstreamProtocol::Openai => &OPENAI_UPSTREAM_ADAPTER,
        UpstreamProtocol::Gemini => &GEMINI_UPSTREAM_ADAPTER,
        UpstreamProtocol::Anthropic => &ANTHROPIC_UPSTREAM_ADAPTER,
        UpstreamProtocol::Responses => &RESPONSES_UPSTREAM_ADAPTER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downstream_registry_contains_exactly_the_four_public_protocols() {
        for (protocol, expected_name) in [
            (DownstreamProtocol::Openai, "openai"),
            (DownstreamProtocol::Gemini, "gemini"),
            (DownstreamProtocol::Anthropic, "anthropic"),
            (DownstreamProtocol::Responses, "responses"),
        ] {
            let adapter = downstream_adapter_for(protocol);
            assert_eq!(adapter.protocol, protocol);
            assert_eq!(adapter.name, expected_name);
        }
    }

    #[test]
    fn upstream_registry_contains_exactly_the_four_wire_protocols() {
        for (protocol, expected_name) in [
            (UpstreamProtocol::Openai, "openai"),
            (UpstreamProtocol::Gemini, "gemini"),
            (UpstreamProtocol::Anthropic, "anthropic"),
            (UpstreamProtocol::Responses, "responses"),
        ] {
            let adapter = upstream_adapter_for(protocol);
            assert_eq!(adapter.protocol, protocol);
            assert_eq!(adapter.name, expected_name);
        }
    }
}
