use std::net::IpAddr;

use cyder_domain::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    enums::{DownstreamProtocol, RequestOperation, RequestStreamMode},
    request_evidence::{
        EvidenceEnvelopePayload, RequestedModelNamespace, RequestedModelVariant, UrlSnapshot,
    },
};

use super::*;

pub(super) const PATCH_SNAPSHOT_SCHEMA_VERSION: u32 = 1;
pub(super) const PATCH_SNAPSHOT_DIGEST_DOMAIN: &str = "request_record.patch_snapshot";
pub(super) const PATCH_SNAPSHOT_MAX_BYTES: usize = 4096;

impl NewTerminalRequestRecordAggregate {
    pub(crate) fn try_from_envelope<E>(
        record_id: i64,
        persisted_at: i64,
        envelope: &E,
    ) -> Result<Self, PersistenceError>
    where
        E: EvidenceEnvelopePayload + ?Sized,
    {
        let domain_record = envelope.request_record();
        let record = domain_record.facts();
        if record_id <= 0 || persisted_at < record.timing.received_at {
            return Err(invalid_mapping("record identity or persisted_at"));
        }
        let target = record.target.as_ref();
        let selected_api = target.and_then(|target| target.channel_api.as_ref());
        let provider_credential = selected_api.and_then(|api| api.provider_credential());
        let error = record.outcome.error.as_ref();
        let downstream_route_id = downstream_route_id(domain_record)?;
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
        let dispatched_protocol = if record.timing.upstream_request_sent_at.is_some() {
            Some(
                selected_api
                    .ok_or_else(|| invalid_mapping("dispatch selected API"))?
                    .identity()
                    .request_contract()
                    .wire_protocol(),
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
            provider_credential_id: provider_credential.map(|credential| credential.id()),
            operation: record.operation,
            downstream_protocol: record.downstream_protocol,
            upstream_protocol: dispatched_protocol,
            stream_mode: record.stream_mode,
            requested_model_name: record.requested_model_name.clone(),
            requested_model_namespace: match domain_record.requested_model_namespace() {
                RequestedModelNamespace::Physical => "PHYSICAL",
                RequestedModelNamespace::Logical => "LOGICAL",
            }
            .to_string(),
            requested_model_variant: match domain_record.requested_model_variant() {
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
            channel_snapshot_record_id: selected_api.map(|_| record_id),
        };
        let detail = NewTerminalRequestRecordDetailRow {
            request_record_id: record_id,
            evidence_schema_version,
            evidence_content_sha256,
            client_ip,
            downstream_route_id: downstream_route_id.to_string(),
            base_requested_model_name: record.base_requested_model_name.clone(),
            resolved_patch_suffix: record.resolved_patch_suffix.clone(),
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
        let channel_api = selected_api
            .map(|api| {
                let identity = api.identity();
                let patch = api
                    .request_patch()
                    .map(|patch| {
                        let codec = CanonicalJsonCodec::try_new(
                            PATCH_SNAPSHOT_MAX_BYTES,
                            MAX_CANONICAL_JSON_DEPTH,
                        )
                        .map_err(|_| invalid_mapping("Patch snapshot codec"))?;
                        let canonical = codec
                            .encode(patch)
                            .map_err(|_| invalid_mapping("Patch snapshot payload"))?;
                        let digest = ContentDigest::compute(
                            PATCH_SNAPSHOT_DIGEST_DOMAIN,
                            PATCH_SNAPSHOT_SCHEMA_VERSION,
                            &canonical,
                        )
                        .map_err(|_| invalid_mapping("Patch snapshot digest"))?;
                        let payload = String::from_utf8(canonical.into_vec())
                            .map_err(|_| invalid_mapping("Patch snapshot UTF-8"))?;
                        Ok::<_, PersistenceError>((payload, digest.as_bytes().to_vec()))
                    })
                    .transpose()?;
                let url = record
                    .upstream
                    .as_ref()
                    .and_then(|upstream| upstream.request_url.as_ref());
                Ok::<_, PersistenceError>(RequestChannelApiSnapshotRow {
                    request_record_id: record_id,
                    provider_id: identity.provider_id(),
                    provider_version_id: identity.provider_version_id(),
                    model_id: identity.model_id(),
                    model_version_id: identity.model_version_id(),
                    channel_type: enum_storage_name(identity.api().channel_type)?,
                    api_id: enum_storage_name(identity.api().api_id)?,
                    request_contract: enum_storage_name(identity.request_contract())?,
                    rules_version: i32::try_from(identity.rules_version().0)
                        .map_err(|_| invalid_mapping("channel rules version"))?,
                    selection_reason: api.selection_reason().as_str().to_string(),
                    provider_credential_id: provider_credential.map(|credential| credential.id()),
                    credential_form: provider_credential
                        .map(|credential| enum_storage_name(credential.credential_form()))
                        .transpose()?,
                    credential_key_prefix: provider_credential
                        .map(|credential| credential.key_prefix().to_string()),
                    credential_key_last4: provider_credential
                        .map(|credential| credential.key_last4().to_string()),
                    patch_snapshot_schema_version: patch
                        .as_ref()
                        .map(|_| PATCH_SNAPSHOT_SCHEMA_VERSION as i32),
                    patch_snapshot_payload: patch.as_ref().map(|(payload, _)| payload.clone()),
                    patch_snapshot_sha256: patch.map(|(_, digest)| digest),
                    actual_upstream_method: record
                        .upstream
                        .as_ref()
                        .and_then(|upstream| upstream.method.clone()),
                    actual_upstream_url: url.map(|url| url.value().to_string()),
                    actual_upstream_url_truncated: url.map(UrlSnapshot::truncated),
                    actual_upstream_url_original_bytes: url
                        .map(|url| checked_i64(url.original_bytes(), "actual upstream URL"))
                        .transpose()?,
                })
            })
            .transpose()?;
        Ok(Self {
            parent,
            detail,
            channel_api,
        })
    }
}

fn downstream_route_id(record: &DomainRequestRecord) -> Result<&'static str, PersistenceError> {
    let record = record.facts();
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

pub(super) fn enum_storage_name<T: Serialize>(value: T) -> Result<String, PersistenceError> {
    serde_json::to_value(value)
        .map_err(|_| invalid_mapping("channel enum encoding"))?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid_mapping("channel enum encoding"))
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
    use cyder_domain::request_evidence::EvidenceEnvelopeV15;

    fn envelope(record: DomainRequestRecord) -> EvidenceEnvelopeV15 {
        super::super::fixtures::terminal_envelope_fixture(record).unwrap()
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
        assert_eq!(mapped.parent.channel_snapshot_record_id, Some(71));
        assert_eq!(mapped.parent.provider_credential_id, Some(501));
        assert_eq!(
            mapped.parent.upstream_protocol,
            Some(UpstreamProtocol::Openai)
        );
        assert_eq!(mapped.detail.request_record_id, 71);
        assert_eq!(mapped.detail.evidence_schema_version, 15);
        assert_eq!(mapped.detail.evidence_content_sha256.len(), 32);
        assert_eq!(mapped.detail.downstream_route_id, "OPENAI_CHAT_COMPLETIONS");
        assert_eq!(
            mapped.detail.upstream_request_sent_at,
            Some(received_at + 10)
        );
        let snapshot = mapped.channel_api.unwrap();
        assert_eq!(snapshot.provider_version_id, 202);
        assert_eq!(snapshot.model_version_id, 302);
        assert_eq!(snapshot.channel_type, "OPENAI");
        assert_eq!(snapshot.api_id, "chat_completions");
        assert_eq!(snapshot.request_contract, "CHAT_COMPLETIONS");
        assert_eq!(snapshot.rules_version, 1);
        assert_eq!(snapshot.selection_reason, "PROTOCOL_MATCH");
        assert_eq!(snapshot.credential_form.as_deref(), Some("API_KEY"));
        assert_eq!(snapshot.credential_key_prefix.as_deref(), Some("sk-test"));
        assert_eq!(snapshot.patch_snapshot_schema_version, Some(1));
        let patch = snapshot.patch_snapshot_payload.as_ref().unwrap();
        let canonical =
            CanonicalJsonCodec::try_new(PATCH_SNAPSHOT_MAX_BYTES, MAX_CANONICAL_JSON_DEPTH)
                .unwrap()
                .canonicalize(patch.as_bytes())
                .unwrap();
        assert_eq!(canonical.as_slice(), patch.as_bytes());
        assert_eq!(
            snapshot.patch_snapshot_sha256.as_deref(),
            Some(
                ContentDigest::compute(
                    PATCH_SNAPSHOT_DIGEST_DOMAIN,
                    PATCH_SNAPSHOT_SCHEMA_VERSION,
                    &canonical
                )
                .unwrap()
                .as_bytes()
                .as_slice()
            )
        );
        let patch: serde_json::Value = serde_json::from_str(patch).unwrap();
        assert_eq!(patch["provider_id"], 201);
        assert_eq!(patch["model_id"], 301);
        assert_eq!(patch["executable"], true);
        assert!(patch["provider_base"].is_null());
        let request_target = snapshot.actual_upstream_url.unwrap();
        assert!(request_target.starts_with("https://upstream.example/v1/chat/completions?"));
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
        assert_eq!(mapped.parent.channel_snapshot_record_id, None);
        assert!(mapped.channel_api.is_none());
        assert!(envelope.usage_fact().is_none());
        assert!(envelope.initial_cost_fact().is_none());
    }

    #[test]
    fn client_ip_is_parsed_and_canonicalized_at_the_mapping_boundary() {
        let received_at = 1_788_206_400_000;
        let mut record =
            success_record_fixture("00000000-0000-4000-8000-000000000073", received_at)
                .facts()
                .clone();
        record.client_ip = Some("not-an-ip".to_string());
        let envelope = envelope(DomainRequestRecord::try_new(record).unwrap());
        assert!(
            NewTerminalRequestRecordAggregate::try_from_envelope(73, received_at + 51, &envelope,)
                .is_err()
        );
    }
}
