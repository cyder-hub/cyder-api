use std::net::IpAddr;

use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation, RequestStreamMode},
    request_evidence::{
        EvidenceEnvelopePayload, RequestedModelNamespace, RequestedModelVariant, UrlSnapshot,
    },
};

use super::*;

impl NewTerminalRequestRecordAggregate {
    pub(crate) fn try_from_envelope<E>(
        record_id: i64,
        persisted_at: i64,
        envelope: &E,
    ) -> Result<Self, PersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        let record = envelope.request_record();
        if record_id <= 0 || persisted_at < record.timing.received_at {
            return Err(invalid_mapping("record identity or persisted_at"));
        }
        let target = record.target.as_ref();
        let source = target.and_then(|target| target.source.as_ref());
        let provider_credential = source.and_then(|source| source.provider_credential.as_ref());
        let error = record.outcome.error.as_ref();
        let downstream_route_id = downstream_route_id(record)?;
        let client_ip = record
            .client_ip
            .as_deref()
            .map(|value| {
                value
                    .parse::<IpAddr>()
                    .map(|address| address.to_string())
                    .map_err(|_| invalid_mapping("client_ip"))
            })
            .transpose()?;
        let (
            upstream_request_target,
            upstream_request_target_truncated,
            upstream_request_target_original_bytes,
        ) = request_target_columns(
            record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.request_url.as_ref()),
        )?;
        let dispatched_protocol = if record.timing.upstream_request_sent_at.is_some() {
            Some(
                source
                    .ok_or_else(|| invalid_mapping("dispatch Source"))?
                    .upstream_protocol,
            )
        } else {
            None
        };
        let evidence_schema_version = i32::try_from(envelope.schema_version())
            .map_err(|_| invalid_mapping("evidence schema version"))?;
        let evidence_content_sha256 = decode_sha256(envelope.content_sha256())?;

        let parent = NewTerminalRequestRecordRow {
            record_id,
            request_id: record.request_id.as_str().to_string(),
            client_request_id: record.client_request_id.clone(),
            api_key_id: record.api_key.id,
            api_key_version_id: record.api_key.version_id,
            api_key_credential_id: record.api_key.credential_id,
            logical_model_id: record.logical_model.as_ref().map(|model| model.id),
            logical_model_version_id: record.logical_model.as_ref().map(|model| model.version_id),
            provider_id: target.map(|target| target.provider.id),
            provider_version_id: target.map(|target| target.provider.version_id),
            model_id: target.map(|target| target.model.id),
            model_version_id: target.map(|target| target.model.version_id),
            source_id: source.map(|source| source.id),
            source_version_id: source.map(|source| source.version_id),
            provider_credential_id: provider_credential.map(|credential| credential.id),
            operation: record.operation,
            downstream_protocol: record.downstream_protocol,
            upstream_protocol: dispatched_protocol,
            stream_mode: record.stream_mode,
            requested_model_name: record.requested_model_name.clone(),
            requested_model_namespace: match record.requested_model_namespace() {
                RequestedModelNamespace::Physical => "PHYSICAL",
                RequestedModelNamespace::Logical => "LOGICAL",
            }
            .to_string(),
            requested_model_variant: match record.requested_model_variant() {
                RequestedModelVariant::Base => "BASE",
                RequestedModelVariant::Suffix => "SUFFIX",
            }
            .to_string(),
            status: record.outcome.status,
            terminal_stage: record.outcome.stage,
            visibility: record.outcome.visibility,
            error_code: error.map(|error| error.code.as_str().to_string()),
            received_at: record.timing.received_at,
            persisted_at,
            total_duration_ms: record.timing.total_duration_ms,
            upstream_request_sent_after_ms: record.timing.upstream_request_sent_after_ms,
            first_response_body_after_ms: record.timing.first_response_body_after_ms,
            first_token_after_ms: record.timing.first_token_after_ms,
        };
        let detail = NewTerminalRequestRecordDetailRow {
            request_record_id: record_id,
            evidence_schema_version,
            evidence_content_sha256,
            client_ip,
            downstream_route_id: downstream_route_id.to_string(),
            base_requested_model_name: record.base_requested_model_name.clone(),
            resolved_patch_suffix: record.resolved_patch_suffix.clone(),
            source_selection_reason: source
                .map(|source| source.selection_reason.as_key().to_string()),
            upstream_request_target,
            upstream_request_target_truncated,
            upstream_request_target_original_bytes,
            upstream_outcome: record.upstream_outcome,
            actual_response_mode: record.actual_response_mode,
            upstream_http_status: record
                .upstream
                .as_ref()
                .and_then(|upstream| upstream.http_status)
                .map(i32::from),
            downstream_http_status: record.downstream_http_status.map(i32::from),
            error_http_status: error.map(|error| i32::from(error.http_status)),
            timeout_phase: error.and_then(|error| error.timeout_phase),
            retry_after_seconds: error
                .and_then(|error| error.retry_after_seconds)
                .map(|value| checked_i64(value, "retry_after_seconds"))
                .transpose()?,
            error_summary: error.map(|error| error.summary().to_string()),
            error_summary_truncated: error.map(|error| error.summary_truncated()),
            error_summary_original_bytes: error
                .map(|error| checked_i64(error.summary_original_bytes(), "error_summary"))
                .transpose()?,
            upstream_request_sent_at: record.timing.upstream_request_sent_at,
            upstream_response_headers_after_ms: record.timing.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: record.timing.upstream_first_body_chunk_after_ms,
            max_upstream_response_idle_ms: record.timing.max_upstream_response_idle_ms,
        };
        if parent.upstream_request_sent_after_ms.is_some()
            != detail.upstream_request_sent_at.is_some()
        {
            return Err(invalid_mapping("dispatch wall-clock/offset shape"));
        }
        Ok(Self { parent, detail })
    }
}

fn downstream_route_id(record: &DomainRequestRecord) -> Result<&'static str, PersistenceError> {
    let path = record
        .downstream_request_url
        .as_ref()
        .map(UrlSnapshot::value)
        .and_then(|value| value.split('?').next())
        .ok_or_else(|| invalid_mapping("downstream_route_id"))?;
    let suffix = |value: &str| path.ends_with(value);
    match (record.downstream_protocol, record.operation) {
        (DownstreamProtocol::Openai, RequestOperation::Generation)
            if suffix("/chat/completions") =>
        {
            Ok("OPENAI_CHAT_COMPLETIONS")
        }
        (DownstreamProtocol::Openai, RequestOperation::Embedding) if suffix("/embeddings") => {
            Ok("OPENAI_EMBEDDINGS")
        }
        (DownstreamProtocol::Openai, RequestOperation::Rerank) if suffix("/rerank") => {
            Ok("OPENAI_RERANK")
        }
        (DownstreamProtocol::Openai, RequestOperation::ModelsList) if suffix("/models") => {
            Ok("OPENAI_MODELS")
        }
        (DownstreamProtocol::Responses, RequestOperation::Generation) if suffix("/responses") => {
            Ok("RESPONSES_CREATE")
        }
        (DownstreamProtocol::Responses, RequestOperation::ModelsList) if suffix("/models") => {
            Ok("RESPONSES_MODELS")
        }
        (DownstreamProtocol::Anthropic, RequestOperation::Generation) if suffix("/messages") => {
            Ok("ANTHROPIC_MESSAGES")
        }
        (DownstreamProtocol::Anthropic, RequestOperation::CountTokens)
            if suffix("/messages/count_tokens") =>
        {
            Ok("ANTHROPIC_COUNT_TOKENS")
        }
        (DownstreamProtocol::Anthropic, RequestOperation::ModelsList) if suffix("/models") => {
            Ok("ANTHROPIC_MODELS")
        }
        (DownstreamProtocol::Gemini, RequestOperation::Generation)
            if path.ends_with(":streamGenerateContent")
                || (record.stream_mode == RequestStreamMode::Streaming
                    && path.contains(":streamGenerateContent")) =>
        {
            Ok("GEMINI_STREAM_GENERATE_CONTENT")
        }
        (DownstreamProtocol::Gemini, RequestOperation::Generation)
            if path.ends_with(":generateContent") =>
        {
            Ok("GEMINI_GENERATE_CONTENT")
        }
        (DownstreamProtocol::Gemini, RequestOperation::Embedding)
            if path.ends_with(":embedContent") =>
        {
            Ok("GEMINI_EMBED_CONTENT")
        }
        (DownstreamProtocol::Gemini, RequestOperation::Embedding)
            if path.ends_with(":batchEmbedContents") =>
        {
            Ok("GEMINI_BATCH_EMBED_CONTENT")
        }
        (DownstreamProtocol::Gemini, RequestOperation::CountTokens)
            if path.ends_with(":countTokens") =>
        {
            Ok("GEMINI_COUNT_TOKENS")
        }
        (DownstreamProtocol::Gemini, RequestOperation::ModelsList) if suffix("/models") => {
            Ok("GEMINI_MODELS")
        }
        _ => Err(invalid_mapping("downstream route/protocol/operation")),
    }
}

fn request_target_columns(
    snapshot: Option<&UrlSnapshot>,
) -> Result<(Option<String>, Option<bool>, Option<i64>), PersistenceError> {
    let Some(snapshot) = snapshot else {
        return Ok((None, None, None));
    };
    let value = snapshot.value();
    let (target, removed_prefix_bytes) = if value.starts_with('/') {
        (value, 0)
    } else {
        let scheme_end = value
            .find("://")
            .ok_or_else(|| invalid_mapping("upstream_request_target"))?;
        let authority_end = value[scheme_end + 3..]
            .find('/')
            .map(|offset| scheme_end + 3 + offset)
            .unwrap_or(value.len());
        (&value[authority_end..], authority_end)
    };
    let target = if target.is_empty() { "/" } else { target };
    if target.len() > 4096 {
        return Err(invalid_mapping("upstream_request_target size"));
    }
    let original_bytes = snapshot
        .original_bytes()
        .saturating_sub(removed_prefix_bytes)
        .max(target.len());
    Ok((
        Some(target.to_string()),
        Some(snapshot.truncated()),
        Some(checked_i64(original_bytes, "upstream_request_target")?),
    ))
}

fn decode_sha256(value: &str) -> Result<Vec<u8>, PersistenceError> {
    if value.len() != 64 {
        return Err(invalid_mapping("evidence_content_sha256"));
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let high = hex_nibble(pair[0])?;
            let low = hex_nibble(pair[1])?;
            Ok((high << 4) | low)
        })
        .collect()
}

fn hex_nibble(value: u8) -> Result<u8, PersistenceError> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        _ => Err(invalid_mapping("evidence_content_sha256")),
    }
}

fn checked_i64<T>(value: T, field: &'static str) -> Result<i64, PersistenceError>
where
    T: TryInto<i64>,
{
    value.try_into().map_err(|_| {
        PersistenceError::InternalServerError(Some(format!(
            "RequestRecord {field} does not fit BIGINT"
        )))
    })
}

fn invalid_mapping(field: &'static str) -> PersistenceError {
    PersistenceError::InternalServerError(Some(format!(
        "RequestRecord terminal mapping rejected {field}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request_record::{models_list_record_fixture, success_record_fixture};
    use cyder_domain::request_evidence::EvidenceEnvelopeV11;

    fn envelope(record: DomainRequestRecord) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .unwrap()
    }

    #[test]
    fn terminal_mapping_splits_hot_identity_and_required_detail() {
        let received_at = 1_788_206_400_000;
        let envelope = envelope(success_record_fixture(
            "00000000-0000-4000-8000-000000000071",
            received_at,
        ));
        let mapped =
            NewTerminalRequestRecordAggregate::try_from_envelope(71, received_at + 51, &envelope)
                .unwrap();
        assert_eq!(mapped.parent.record_id, 71);
        assert_eq!(mapped.parent.api_key_version_id, 102);
        assert_eq!(mapped.parent.api_key_credential_id, 103);
        assert_eq!(mapped.parent.provider_version_id, Some(202));
        assert_eq!(mapped.parent.model_version_id, Some(302));
        assert_eq!(mapped.parent.source_version_id, Some(402));
        assert_eq!(mapped.parent.provider_credential_id, Some(501));
        assert_eq!(
            mapped.parent.upstream_protocol,
            Some(UpstreamProtocol::Openai)
        );
        assert_eq!(mapped.detail.request_record_id, 71);
        assert_eq!(mapped.detail.evidence_content_sha256.len(), 32);
        assert_eq!(mapped.detail.downstream_route_id, "OPENAI_CHAT_COMPLETIONS");
        assert_eq!(
            mapped.detail.upstream_request_sent_at,
            Some(received_at + 10)
        );
        let request_target = mapped.detail.upstream_request_target.unwrap();
        assert!(request_target.starts_with("/v1/chat/completions?"));
        assert!(!request_target.contains("upstream.example"));
        assert!(!request_target.contains("secret"));
    }

    #[test]
    fn undispatched_mapping_keeps_dispatch_columns_jointly_empty() {
        let received_at = 1_788_206_400_000;
        let envelope = envelope(models_list_record_fixture(
            "00000000-0000-4000-8000-000000000072",
            received_at,
        ));
        let mapped =
            NewTerminalRequestRecordAggregate::try_from_envelope(72, received_at + 25, &envelope)
                .unwrap();
        assert_eq!(mapped.parent.upstream_protocol, None);
        assert_eq!(mapped.parent.upstream_request_sent_after_ms, None);
        assert_eq!(mapped.detail.upstream_request_sent_at, None);
        assert_eq!(mapped.detail.downstream_route_id, "OPENAI_MODELS");
    }

    #[test]
    fn client_ip_is_parsed_and_canonicalized_at_the_mapping_boundary() {
        let received_at = 1_788_206_400_000;
        let mut record =
            success_record_fixture("00000000-0000-4000-8000-000000000073", received_at);
        record.client_ip = Some("not-an-ip".to_string());
        let envelope = envelope(record);
        assert!(
            NewTerminalRequestRecordAggregate::try_from_envelope(73, received_at + 51, &envelope,)
                .is_err()
        );
    }
}
