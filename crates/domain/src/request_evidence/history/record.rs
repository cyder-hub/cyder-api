//! Frozen Source-bound RequestRecord shape for Evidence V11–V14 only.

use super::profiles::UpstreamProfileType;
use super::*;
use crate::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestOperation, RequestRecordStatus,
    RequestStreamMode, ResponseVisibility, UpstreamOutcome, UpstreamProtocol,
};
use crate::request_evidence::shared::{
    has_upstream_timing, invalid, normalize_method, validate_logical_model, validate_non_empty,
    validate_optional_non_empty, validate_positive,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceSelectionReason {
    ProtocolMatch,
    ProviderDefaultTransform,
    ModelDefaultTransform,
}

impl SourceSelectionReason {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::ProtocolMatch => "protocol_match",
            Self::ProviderDefaultTransform => "provider_default_transform",
            Self::ModelDefaultTransform => "model_default_transform",
        }
    }

    pub fn transform_required(self) -> bool {
        !matches!(self, Self::ProtocolMatch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCredentialSnapshot {
    pub id: i64,
    pub key_prefix: String,
    pub key_last4: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub profile_type: UpstreamProfileType,
    pub base_url: Option<UrlSnapshot>,
    pub upstream_protocol: UpstreamProtocol,
    pub selection_reason: SourceSelectionReason,
    pub provider_credential: Option<ProviderCredentialSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSnapshot {
    pub provider: ProviderSnapshot,
    pub model: ModelSnapshot,
    pub source: Option<SourceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecordInput {
    pub request_id: RequestRecordId,
    pub client_request_id: Option<String>,
    pub api_key: ApiKeySnapshot,
    pub client_ip: Option<String>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub stream_mode: RequestStreamMode,
    pub downstream_method: String,
    pub downstream_request_url: Option<UrlSnapshot>,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub logical_model: Option<LogicalModelSnapshot>,
    pub target: Option<TargetSnapshot>,
    pub upstream: Option<UpstreamSnapshot>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<u16>,
    pub outcome: TerminalOutcome,
    pub timing: RequestTiming,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestRecord {
    pub request_id: RequestRecordId,
    pub client_request_id: Option<String>,
    pub api_key: ApiKeySnapshot,
    pub client_ip: Option<String>,
    pub operation: RequestOperation,
    pub downstream_protocol: DownstreamProtocol,
    pub stream_mode: RequestStreamMode,
    pub downstream_method: String,
    pub downstream_request_url: Option<UrlSnapshot>,
    pub requested_model_name: Option<String>,
    pub base_requested_model_name: Option<String>,
    pub resolved_patch_suffix: Option<String>,
    pub logical_model: Option<LogicalModelSnapshot>,
    pub target: Option<TargetSnapshot>,
    pub upstream: Option<UpstreamSnapshot>,
    pub upstream_outcome: UpstreamOutcome,
    pub actual_response_mode: ActualResponseMode,
    pub downstream_http_status: Option<u16>,
    pub outcome: TerminalOutcome,
    pub timing: RequestTiming,
    _sealed: (),
}

impl RequestRecord {
    pub fn try_new(mut input: RequestRecordInput) -> Result<Self, RequestRecordValidationError> {
        validate_positive("identity.api_key.id", input.api_key.id)?;
        validate_positive("identity.api_key.version_id", input.api_key.version_id)?;
        validate_positive(
            "identity.api_key.credential_id",
            input.api_key.credential_id,
        )?;
        validate_non_empty("identity.api_key.name", &input.api_key.name)?;
        validate_non_empty("identity.api_key.key_prefix", &input.api_key.key_prefix)?;
        validate_non_empty("identity.api_key.key_last4", &input.api_key.key_last4)?;

        input.downstream_method =
            normalize_method("request.downstream_method", &input.downstream_method)?;

        validate_optional_non_empty(
            "identity.client_request_id",
            input.client_request_id.as_deref(),
        )?;
        validate_optional_non_empty("identity.client_ip", input.client_ip.as_deref())?;
        validate_optional_non_empty(
            "request.requested_model_name",
            input.requested_model_name.as_deref(),
        )?;
        validate_optional_non_empty(
            "request.base_requested_model_name",
            input.base_requested_model_name.as_deref(),
        )?;
        validate_optional_non_empty(
            "request.resolved_patch_suffix",
            input.resolved_patch_suffix.as_deref(),
        )?;
        validate_logical_model(input.logical_model.as_ref())?;
        if input.logical_model.is_some() && input.requested_model_name.is_none() {
            return Err(invalid(
                "request.requested_model_name",
                "logical resolution requires a requested model name",
            ));
        }
        if input.resolved_patch_suffix.is_some()
            && (input.requested_model_name.is_none() || input.base_requested_model_name.is_none())
        {
            return Err(invalid(
                "request.resolved_patch_suffix",
                "suffix resolution requires requested and base model names",
            ));
        }

        if input.operation != RequestOperation::Generation
            && input.stream_mode != RequestStreamMode::NonStreaming
        {
            return Err(invalid(
                "request.stream_mode",
                "non-generation operations must be NON_STREAMING",
            ));
        }
        if input.stream_mode == RequestStreamMode::Unknown
            && (input.operation != RequestOperation::Generation
                || input.outcome.status == RequestRecordStatus::Success
                || input.outcome.stage != ExecutionStage::Parse)
        {
            return Err(invalid(
                "request.stream_mode",
                "UNKNOWN is only valid for generation failures during body parsing",
            ));
        }

        validate_target(input.target.as_ref())?;
        validate_upstream(input.target.as_ref(), input.upstream.as_mut())?;
        validate_actual_response(input.actual_response_mode, input.downstream_http_status)?;
        let dispatched = has_upstream_timing(&input.timing);
        if (input.upstream_outcome == UpstreamOutcome::NotDispatched) == dispatched {
            return Err(invalid(
                "upstream.outcome",
                "NOT_DISPATCHED must match absence of upstream dispatch timing",
            ));
        }

        if input.operation == RequestOperation::ModelsList {
            if input.target.is_some()
                || input.upstream.is_some()
                || has_upstream_timing(&input.timing)
                || input.upstream_outcome != UpstreamOutcome::NotDispatched
            {
                return Err(invalid(
                    "request.operation",
                    "MODELS_LIST cannot contain target, upstream, outcome, or upstream timing facts",
                ));
            }
        }

        match input.outcome.status {
            RequestRecordStatus::Success => {
                if input.outcome.error.is_some()
                    || input.outcome.stage != ExecutionStage::DownstreamSend
                {
                    return Err(invalid(
                        "outcome.status",
                        "SUCCESS must terminate at downstream_send without error facts",
                    ));
                }
                match input.actual_response_mode {
                    ActualResponseMode::NonStreaming
                        if input.outcome.visibility != ResponseVisibility::HeadersCommitted =>
                    {
                        return Err(invalid(
                            "outcome.visibility",
                            "successful finite responses must commit headers",
                        ));
                    }
                    ActualResponseMode::Streaming
                        if !matches!(
                            input.outcome.visibility,
                            ResponseVisibility::HeadersCommitted | ResponseVisibility::BodyStarted
                        ) =>
                    {
                        return Err(invalid(
                            "outcome.visibility",
                            "successful SSE responses must commit headers or start the body",
                        ));
                    }
                    ActualResponseMode::NotFormed => {
                        return Err(invalid(
                            "outcome.actual_response_mode",
                            "SUCCESS requires a formed downstream response",
                        ));
                    }
                    ActualResponseMode::NonStreaming | ActualResponseMode::Streaming => {}
                }
                if input.operation != RequestOperation::ModelsList
                    && (input
                        .target
                        .as_ref()
                        .and_then(|target| target.source.as_ref())
                        .is_none()
                        || input.upstream.is_none())
                {
                    return Err(invalid(
                        "target",
                        "successful model execution requires target, source, and upstream facts",
                    ));
                }
            }
            RequestRecordStatus::Error | RequestRecordStatus::Cancelled => {
                if input.outcome.error.is_none() {
                    return Err(invalid(
                        "outcome.error_code",
                        "ERROR and CANCELLED require structured error facts",
                    ));
                }
            }
        }

        if input.timing.upstream_request_sent_after_ms.is_some() && input.upstream.is_none() {
            return Err(invalid(
                "timing.upstream_request_sent_after_ms",
                "upstream timing requires upstream facts",
            ));
        }

        Ok(Self {
            request_id: input.request_id,
            client_request_id: input.client_request_id,
            api_key: input.api_key,
            client_ip: input.client_ip,
            operation: input.operation,
            downstream_protocol: input.downstream_protocol,
            stream_mode: input.stream_mode,
            downstream_method: input.downstream_method,
            downstream_request_url: input.downstream_request_url,
            requested_model_name: input.requested_model_name,
            base_requested_model_name: input.base_requested_model_name,
            resolved_patch_suffix: input.resolved_patch_suffix,
            logical_model: input.logical_model,
            target: input.target,
            upstream: input.upstream,
            upstream_outcome: input.upstream_outcome,
            actual_response_mode: input.actual_response_mode,
            downstream_http_status: input.downstream_http_status,
            outcome: input.outcome,
            timing: input.timing,
            _sealed: (),
        })
    }

    pub const fn requested_model_namespace(&self) -> RequestedModelNamespace {
        if self.logical_model.is_some() {
            RequestedModelNamespace::Logical
        } else {
            RequestedModelNamespace::Physical
        }
    }

    pub const fn requested_model_variant(&self) -> RequestedModelVariant {
        if self.resolved_patch_suffix.is_some() {
            RequestedModelVariant::Suffix
        } else {
            RequestedModelVariant::Base
        }
    }
}

fn validate_target(target: Option<&TargetSnapshot>) -> Result<(), RequestRecordValidationError> {
    let Some(target) = target else {
        return Ok(());
    };
    validate_positive("target.provider.id", target.provider.id)?;
    validate_positive("target.provider.version_id", target.provider.version_id)?;
    validate_non_empty(
        "target.provider.provider_key",
        &target.provider.provider_key,
    )?;
    validate_non_empty("target.provider.name", &target.provider.name)?;
    validate_positive("target.model.id", target.model.id)?;
    validate_positive("target.model.version_id", target.model.version_id)?;
    validate_non_empty("target.model.name", &target.model.name)?;
    validate_non_empty(
        "target.model.real_model_name",
        &target.model.real_model_name,
    )?;

    if let Some(source) = &target.source {
        validate_positive("target.source.id", source.id)?;
        validate_positive("target.source.version_id", source.version_id)?;
        if let Some(credential) = &source.provider_credential {
            validate_positive("target.provider_credential.id", credential.id)?;
            validate_non_empty(
                "target.provider_credential.key_prefix",
                &credential.key_prefix,
            )?;
            validate_non_empty(
                "target.provider_credential.key_last4",
                &credential.key_last4,
            )?;
        }
    }
    Ok(())
}

fn validate_upstream(
    target: Option<&TargetSnapshot>,
    upstream: Option<&mut UpstreamSnapshot>,
) -> Result<(), RequestRecordValidationError> {
    let Some(upstream) = upstream else {
        return Ok(());
    };
    if target.and_then(|target| target.source.as_ref()).is_none() {
        return Err(invalid(
            "upstream",
            "upstream facts require a selected source",
        ));
    }
    if upstream.method.is_none() && upstream.request_url.is_none() && upstream.http_status.is_none()
    {
        return Err(invalid("upstream", "must contain at least one formed fact"));
    }
    if let Some(method) = &upstream.method {
        upstream.method = Some(normalize_method("upstream.method", method)?);
    }
    if let Some(status) = upstream.http_status
        && !(100..=599).contains(&status)
    {
        return Err(invalid(
            "upstream.http_status",
            "must be a valid HTTP status",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::{ModelKind, ProxyErrorCode, TimeoutPhase};
    use crate::request_evidence::normalization::normalize_url;

    fn timing() -> RequestTiming {
        RequestTiming::try_new(RequestTimingInput {
            received_at: 1_700_000_000_000,
            total_duration_ms: 100,
            upstream_request_sent_at: Some(1_700_000_000_015),
            upstream_request_sent_after_ms: Some(10),
            upstream_response_headers_after_ms: Some(30),
            upstream_first_body_chunk_after_ms: Some(40),
            first_response_body_after_ms: Some(50),
            first_token_after_ms: Some(60),
            max_upstream_response_idle_ms: Some(20),
        })
        .expect("timing should be valid")
    }

    fn target() -> TargetSnapshot {
        TargetSnapshot {
            provider: ProviderSnapshot {
                id: 2,
                version_id: 20,
                provider_key: "openai".to_string(),
                name: "OpenAI".to_string(),
            },
            model: ModelSnapshot {
                id: 3,
                version_id: 30,
                name: "gpt".to_string(),
                real_model_name: "gpt-upstream".to_string(),
                model_kind: ModelKind::Chat,
            },
            source: Some(SourceSnapshot {
                id: 4,
                version_id: 40,
                profile_type: UpstreamProfileType::Openai,
                base_url: normalize_url("https://api.example.com/v1"),
                upstream_protocol: UpstreamProtocol::Openai,
                selection_reason: SourceSelectionReason::ProtocolMatch,
                provider_credential: Some(ProviderCredentialSnapshot {
                    id: 5,
                    key_prefix: "sk-a".to_string(),
                    key_last4: "last".to_string(),
                }),
            }),
        }
    }

    fn success_input() -> RequestRecordInput {
        RequestRecordInput {
            request_id: RequestRecordId::parse("2f1cc9e5-12f7-45eb-a020-71a0b742fef2")
                .expect("request id should be canonical"),
            client_request_id: Some("client-1".to_string()),
            api_key: ApiKeySnapshot {
                id: 1,
                version_id: 10,
                credential_id: 11,
                name: "operator-key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "post".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/chat/completions?token=x"),
            requested_model_name: Some("gpt".to_string()),
            base_requested_model_name: Some("gpt".to_string()),
            resolved_patch_suffix: None,
            logical_model: None,
            target: Some(target()),
            upstream: Some(UpstreamSnapshot {
                method: Some("post".to_string()),
                request_url: normalize_url("https://api.example.com/v1/chat/completions?key=x"),
                http_status: Some(200),
            }),
            upstream_outcome: UpstreamOutcome::Succeeded,
            actual_response_mode: ActualResponseMode::NonStreaming,
            downstream_http_status: Some(200),
            outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
            timing: timing(),
        }
    }

    fn error_facts(code: ProxyErrorCode) -> ErrorFacts {
        ErrorFacts::try_new(code, 400, None, None, "Public failure")
            .expect("error facts should be valid")
    }

    #[test]
    fn request_record_id_requires_canonical_uuid_text() {
        assert!(RequestRecordId::parse("2F1CC9E5-12F7-45EB-A020-71A0B742FEF2").is_err());
        assert!(RequestRecordId::parse("not-a-uuid").is_err());
    }

    #[test]
    fn logical_model_snapshot_validates_identity_name_and_revision() {
        let mut valid = success_input();
        valid.logical_model = Some(LogicalModelSnapshot {
            id: 41,
            version_id: 410,
            name: "public-model".to_string(),
            revision: 0,
        });
        let record = RequestRecord::try_new(valid).expect("logical snapshot should be valid");
        assert_eq!(
            record.logical_model,
            Some(LogicalModelSnapshot {
                id: 41,
                version_id: 410,
                name: "public-model".to_string(),
                revision: 0,
            })
        );

        for snapshot in [
            LogicalModelSnapshot {
                id: 0,
                version_id: 410,
                name: "public-model".to_string(),
                revision: 0,
            },
            LogicalModelSnapshot {
                id: 41,
                version_id: 410,
                name: "bad/name".to_string(),
                revision: 0,
            },
            LogicalModelSnapshot {
                id: 41,
                version_id: 410,
                name: "public-model".to_string(),
                revision: -1,
            },
            LogicalModelSnapshot {
                id: 41,
                version_id: 0,
                name: "public-model".to_string(),
                revision: 0,
            },
        ] {
            let mut invalid = success_input();
            invalid.logical_model = Some(snapshot);
            assert!(RequestRecord::try_new(invalid).is_err());
        }
    }

    #[test]
    fn requested_model_identity_shape_is_derived_from_frozen_resolution() {
        for protocol in DownstreamProtocol::ALL {
            let mut input = success_input();
            input.downstream_protocol = protocol;
            let direct = RequestRecord::try_new(input).expect("direct record");
            assert_eq!(
                direct.requested_model_namespace(),
                RequestedModelNamespace::Physical
            );
            assert_eq!(
                direct.requested_model_variant(),
                RequestedModelVariant::Base
            );
        }

        let mut logical_suffix = success_input();
        logical_suffix.requested_model_name = Some("public.fast".into());
        logical_suffix.base_requested_model_name = Some("public".into());
        logical_suffix.resolved_patch_suffix = Some("fast".into());
        logical_suffix.logical_model = Some(
            LogicalModelSnapshot::try_new(41, 410, "public".into(), 7).expect("logical snapshot"),
        );
        let logical_suffix = RequestRecord::try_new(logical_suffix).expect("logical suffix record");
        assert_eq!(
            logical_suffix.requested_model_namespace(),
            RequestedModelNamespace::Logical
        );
        assert_eq!(
            logical_suffix.requested_model_variant(),
            RequestedModelVariant::Suffix
        );
    }

    #[test]
    fn all_domain_enums_round_trip_using_their_database_and_api_names() {
        for operation in RequestOperation::ALL {
            let json = serde_json::to_string(&operation).expect("operation should serialize");
            assert_eq!(json, format!("\"{}\"", operation.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestOperation>(&json).expect("operation should parse"),
                operation
            );
        }
        for status in RequestRecordStatus::ALL {
            let json = serde_json::to_string(&status).expect("status should serialize");
            assert_eq!(json, format!("\"{}\"", status.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestRecordStatus>(&json).expect("status should parse"),
                status
            );
        }
        for mode in RequestStreamMode::ALL {
            let json = serde_json::to_string(&mode).expect("mode should serialize");
            assert_eq!(json, format!("\"{}\"", mode.as_str()));
            assert_eq!(
                serde_json::from_str::<RequestStreamMode>(&json).expect("mode should parse"),
                mode
            );
        }
        for mode in ActualResponseMode::ALL {
            let json = serde_json::to_string(&mode).expect("actual response mode should serialize");
            assert_eq!(json, format!("\"{}\"", mode.as_str()));
            assert_eq!(
                serde_json::from_str::<ActualResponseMode>(&json)
                    .expect("actual response mode should parse"),
                mode
            );
        }
        for stage in ExecutionStage::ALL {
            let json = serde_json::to_string(&stage).expect("stage should serialize");
            assert_eq!(json, format!("\"{}\"", stage.as_str()));
            assert_eq!(
                serde_json::from_str::<ExecutionStage>(&json).expect("stage should parse"),
                stage
            );
        }
        for visibility in ResponseVisibility::ALL {
            let json = serde_json::to_string(&visibility).expect("visibility should serialize");
            assert_eq!(json, format!("\"{}\"", visibility.as_str()));
            assert_eq!(
                serde_json::from_str::<ResponseVisibility>(&json).expect("visibility should parse"),
                visibility
            );
        }
        for phase in TimeoutPhase::ALL {
            let json = serde_json::to_string(&phase).expect("phase should serialize");
            assert_eq!(json, format!("\"{}\"", phase.as_str()));
            assert_eq!(
                serde_json::from_str::<TimeoutPhase>(&json).expect("phase should parse"),
                phase
            );
        }
        for code in ProxyErrorCode::ALL {
            let json = serde_json::to_string(&code).expect("proxy error code should serialize");
            assert_eq!(json, format!("\"{}\"", code.as_str()));
            assert_eq!(
                serde_json::from_str::<ProxyErrorCode>(&json)
                    .expect("proxy error code should parse"),
                code
            );
        }
        assert!(serde_json::from_str::<ProxyErrorCode>("\"unknown_error\"").is_err());
    }

    #[test]
    fn success_error_and_cancelled_are_the_only_terminal_states() {
        let success = RequestRecord::try_new(success_input()).expect("success should be valid");
        assert_eq!(success.outcome.status, RequestRecordStatus::Success);

        let mut error = success_input();
        error.outcome = TerminalOutcome::error(
            ExecutionStage::Connect,
            ResponseVisibility::NotVisible,
            error_facts(ProxyErrorCode::UpstreamConnectError),
        )
        .expect("non-cancellation error should build");
        assert_eq!(
            RequestRecord::try_new(error)
                .expect("error should be valid")
                .outcome
                .status,
            RequestRecordStatus::Error
        );

        let mut cancelled = success_input();
        cancelled.outcome = TerminalOutcome::cancelled(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::BodyStarted,
            error_facts(ProxyErrorCode::ClientCancelledError),
        )
        .expect("cancellation should build");
        assert_eq!(
            RequestRecord::try_new(cancelled)
                .expect("cancellation should be valid")
                .outcome
                .status,
            RequestRecordStatus::Cancelled
        );

        let mut shutdown = success_input();
        shutdown.outcome = TerminalOutcome::cancelled(
            ExecutionStage::UpstreamResponse,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::GatewayShutdownError,
                503,
                None,
                None,
                "The gateway is shutting down.",
            )
            .expect("gateway shutdown facts should build"),
        )
        .expect("gateway shutdown should be a cancellation");
        assert_eq!(
            RequestRecord::try_new(shutdown)
                .expect("gateway shutdown should be valid")
                .outcome
                .status,
            RequestRecordStatus::Cancelled
        );
    }

    #[test]
    fn terminal_outcome_rejects_error_and_cancellation_code_mismatches() {
        assert!(
            TerminalOutcome::error(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(ProxyErrorCode::ClientCancelledError),
            )
            .is_err()
        );
        assert!(
            TerminalOutcome::error(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(ProxyErrorCode::GatewayShutdownError),
            )
            .is_err()
        );
        assert!(
            TerminalOutcome::cancelled(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(ProxyErrorCode::InvalidRequestError),
            )
            .is_err()
        );
    }

    #[test]
    fn models_list_success_allows_only_non_streaming_gateway_facts() {
        let mut input = success_input();
        input.operation = RequestOperation::ModelsList;
        input.target = None;
        input.upstream = None;
        input.upstream_outcome = UpstreamOutcome::NotDispatched;
        input.requested_model_name = None;
        input.base_requested_model_name = None;
        input.timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1_700_000_000_000,
            total_duration_ms: 2,
            upstream_request_sent_at: None,
            upstream_request_sent_after_ms: None,
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("gateway-only timing should build");
        assert!(RequestRecord::try_new(input.clone()).is_ok());

        input.target = Some(target());
        assert_eq!(
            RequestRecord::try_new(input)
                .expect_err("models list cannot carry target facts")
                .field,
            "request.operation"
        );
    }

    #[test]
    fn stream_mode_contract_rejects_unknown_success_and_streaming_utilities() {
        let mut unknown = success_input();
        unknown.stream_mode = RequestStreamMode::Unknown;
        assert!(RequestRecord::try_new(unknown).is_err());

        let mut utility = success_input();
        utility.operation = RequestOperation::Embedding;
        utility.stream_mode = RequestStreamMode::Streaming;
        assert!(RequestRecord::try_new(utility).is_err());
    }

    #[test]
    fn actual_response_mode_and_status_are_validated_independently_from_intent_and_visibility() {
        let mut streaming_intent_finite_response = success_input();
        streaming_intent_finite_response.stream_mode = RequestStreamMode::Streaming;
        streaming_intent_finite_response.actual_response_mode = ActualResponseMode::NonStreaming;
        streaming_intent_finite_response.downstream_http_status = Some(429);
        streaming_intent_finite_response.outcome = TerminalOutcome::error(
            ExecutionStage::Governance,
            ResponseVisibility::NotVisible,
            ErrorFacts::try_new(
                ProxyErrorCode::RateLimitError,
                429,
                None,
                Some(1),
                "Rate limited",
            )
            .unwrap(),
        )
        .unwrap();
        let record = RequestRecord::try_new(streaming_intent_finite_response)
            .expect("request intent and failure visibility must not define actual response mode");
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(record.downstream_http_status, Some(429));
        assert_eq!(record.outcome.visibility, ResponseVisibility::NotVisible);

        let mut non_stream_intent_actual_sse = success_input();
        non_stream_intent_actual_sse.actual_response_mode = ActualResponseMode::Streaming;
        non_stream_intent_actual_sse.outcome.visibility = ResponseVisibility::BodyStarted;
        let record = RequestRecord::try_new(non_stream_intent_actual_sse)
            .expect("actual SSE visibility must not be rejected by finite request intent");
        assert_eq!(record.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(record.actual_response_mode, ActualResponseMode::Streaming);
        assert_eq!(record.outcome.visibility, ResponseVisibility::BodyStarted);

        let mut streaming_intent_finite_success = success_input();
        streaming_intent_finite_success.stream_mode = RequestStreamMode::Streaming;
        let record = RequestRecord::try_new(streaming_intent_finite_success)
            .expect("finite success visibility must not be rejected by streaming request intent");
        assert_eq!(record.stream_mode, RequestStreamMode::Streaming);
        assert_eq!(
            record.actual_response_mode,
            ActualResponseMode::NonStreaming
        );
        assert_eq!(
            record.outcome.visibility,
            ResponseVisibility::HeadersCommitted
        );

        for (mode, status) in [
            (ActualResponseMode::NotFormed, Some(500)),
            (ActualResponseMode::NonStreaming, None),
            (ActualResponseMode::Streaming, None),
            (ActualResponseMode::NonStreaming, Some(99)),
            (ActualResponseMode::Streaming, Some(600)),
        ] {
            let mut input = success_input();
            input.actual_response_mode = mode;
            input.downstream_http_status = status;
            assert_eq!(
                RequestRecord::try_new(input)
                    .expect_err("invalid actual response facts must be rejected")
                    .field,
                "outcome.downstream_http_status"
            );
        }

        let mut not_formed = success_input();
        not_formed.actual_response_mode = ActualResponseMode::NotFormed;
        not_formed.downstream_http_status = None;
        assert_eq!(
            RequestRecord::try_new(not_formed)
                .expect_err("a successful request must have formed a response")
                .field,
            "outcome.actual_response_mode"
        );
    }

    #[test]
    fn successful_execution_requires_real_target_source_and_upstream_facts() {
        let mut input = success_input();
        input.upstream = None;
        assert_eq!(
            RequestRecord::try_new(input)
                .expect_err("success cannot invent missing upstream")
                .field,
            "target"
        );
    }

    #[test]
    fn terminal_failure_preserves_the_explicit_upstream_outcome() {
        let mut input = success_input();
        input.outcome = TerminalOutcome::error(
            ExecutionStage::Transform,
            ResponseVisibility::NotVisible,
            error_facts(ProxyErrorCode::ProtocolTransformError),
        )
        .expect("error outcome should build");
        let record = RequestRecord::try_new(input).expect("failure record should remain valid");
        assert_eq!(record.upstream_outcome, UpstreamOutcome::Succeeded);
    }

    #[test]
    fn timing_computes_completed_at_and_allows_missing_non_adjacent_stages() {
        let timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1000,
            total_duration_ms: 40,
            upstream_request_sent_at: Some(1_005),
            upstream_request_sent_after_ms: Some(5),
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: Some(20),
            first_response_body_after_ms: None,
            first_token_after_ms: Some(30),
            max_upstream_response_idle_ms: Some(10),
        })
        .expect("missing inapplicable adjacent stages should remain null");

        assert_eq!(timing.completed_at, 1040);
    }

    #[test]
    fn timing_rejects_negative_out_of_bounds_reversed_and_overflow_values() {
        let invalid_inputs = [
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: -1,
                upstream_request_sent_at: None,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: 10,
                upstream_request_sent_at: Some(1_011),
                upstream_request_sent_after_ms: Some(11),
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: 10,
                upstream_request_sent_at: Some(1_008),
                upstream_request_sent_after_ms: Some(8),
                upstream_response_headers_after_ms: Some(7),
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: i64::MAX,
                total_duration_ms: 1,
                upstream_request_sent_at: None,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
            RequestTimingInput {
                received_at: 1000,
                total_duration_ms: 10,
                upstream_request_sent_at: Some(1_005),
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            },
        ];

        for input in invalid_inputs {
            assert!(RequestTiming::try_new(input).is_err());
        }
    }
}
