//! Native terminal capture. This boundary performs no database or upstream I/O.
use cyder_domain::{
    cost::rating::request::{RequestPricingError, rate_request},
    enums::{ActualResponseMode, ExecutionStage},
    request_evidence::{ArtifactInitialManifest, RequestRecordInput, facts::*},
    usage::{observation::UsageProducerProfile, owners::NormalizedRequestUsage},
    user::UserIdentity,
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum TerminalBuildError {
    #[error("{0}")]
    Context(&'static str),
    #[error(transparent)]
    Evidence(#[from] EvidenceError),
    #[error(transparent)]
    Pricing(#[from] RequestPricingError),
}
impl From<&'static str> for TerminalBuildError {
    fn from(value: &'static str) -> Self {
        Self::Context(value)
    }
}
impl TerminalBuildError {
    pub(crate) fn category(&self) -> super::EvidenceErrorCategory {
        match self {
            Self::Pricing(RequestPricingError::MoneyOverflow) => {
                super::EvidenceErrorCategory::Invariant
            }
            _ => super::EvidenceErrorCategory::Validation,
        }
    }
}

#[cfg(test)]
mod money_tests;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub(crate) struct TerminalCapture {
    pub(crate) request_source: RequestSource,
    pub(crate) request_transform_status: TransformStatus,
    pub(crate) response_transform_status: TransformStatus,
    pub(crate) diagnostic: Option<Diagnostic>,
    pub(crate) downstream_url: Option<CapturedUrl>,
    pub(crate) upstream_url: Option<CapturedUrl>,
    pub(crate) patch: Option<(cyder_domain::channel::ApiRequestContractId, PatchEvidence)>,
    pub(crate) usage: NormalizedRequestUsage,
    pub(crate) producer_profile: Option<UsageProducerProfile>,
}

impl Default for TerminalCapture {
    fn default() -> Self {
        Self {
            request_source: RequestSource::Standard,
            request_transform_status: TransformStatus::Unknown,
            response_transform_status: TransformStatus::Unknown,
            diagnostic: None,
            downstream_url: None,
            upstream_url: None,
            patch: None,
            usage: Default::default(),
            producer_profile: None,
        }
    }
}

fn terminal_codec() -> cyder_domain::canonical::CanonicalJsonCodec {
    cyder_domain::canonical::CanonicalJsonCodec::try_new(
        MAX_TERMINAL_BYTES,
        cyder_domain::canonical::MAX_CANONICAL_JSON_DEPTH,
    )
    .expect("fixed whole-request limits")
}

fn warn_diagnostic(
    request_id: &cyder_domain::request_evidence::RequestRecordId,
    reason: &'static str,
) {
    cyder_tools::log::warn!(
        "request diagnostics degraded: request_id={} reason={}",
        request_id.as_str(),
        reason
    );
}

fn sanitize_diagnostic(
    request_id: &cyder_domain::request_evidence::RequestRecordId,
    diagnostic: Option<Diagnostic>,
) -> Option<Diagnostic> {
    let mut diagnostic = diagnostic?;
    for (request, side) in [
        (true, &mut diagnostic.request),
        (false, &mut diagnostic.response),
    ] {
        let mut events = TransformEventCollector::default();
        let mut failed = false;
        for event in std::mem::take(&mut side.events) {
            if matches!(
                event.phase,
                cyder_domain::request_evidence::TransformPhase::RequestDecode
                    | cyder_domain::request_evidence::TransformPhase::RequestEncode
            ) != request
                || events.record(event).is_err()
            {
                failed = true;
            }
        }
        side.events = events.into_events();
        if failed {
            side.unavailable_reason
                .get_or_insert(DiagnosticUnavailableReason::CollectionFailed);
        }
        if side.unavailable_reason.is_some() {
            warn_diagnostic(request_id, "collection_unavailable");
        }
    }
    Some(diagnostic)
}

/// The Writer and capture sink share the database-owned immutable input.
pub(crate) use cyder_database::terminal::TerminalRequestInput;

fn id(value: i64) -> Result<FactId, &'static str> {
    FactId::try_new(value).map_err(|_| "invalid captured historical identity")
}

pub(crate) fn terminal_stage(dispatched: bool, stage: ExecutionStage) -> TerminalStage {
    if !dispatched {
        return match stage {
            ExecutionStage::Receive | ExecutionStage::Authentication => TerminalStage::Admission,
            ExecutionStage::Parse => TerminalStage::Parse,
            _ => TerminalStage::PreDispatch,
        };
    }
    match stage {
        ExecutionStage::DownstreamSend => TerminalStage::DownstreamDelivery,
        ExecutionStage::Transform => TerminalStage::Transform,
        _ => TerminalStage::Upstream,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_terminal_input(
    record_id: i64,
    persisted_at: i64,
    identity: UserIdentity,
    facts: RequestRecordInput,
    capture: TerminalCapture,
    dispatch: Option<crate::service::billing_context::accounting::FrozenDispatchPricing>,
    artifacts: Vec<ArtifactInitialManifest>,
    sensitive_content_summary: Option<cyder_domain::sensitive_content::SensitiveContentSummary>,
) -> Result<TerminalRequestInput, TerminalBuildError> {
    let dispatched = facts.timing.upstream_request_sent_after_ms.is_some();
    let channel = facts.target.as_ref().and_then(|t| t.channel_api.as_ref());
    let pricing = if dispatched {
        let dispatch = dispatch.ok_or("native dispatched request is missing pricing")?;
        if dispatch.rating.request_id() != facts.request_id.as_str()
            || dispatch.credit.as_ref().is_some_and(|credit| {
                credit.user_id != identity.user_id()
                    || facts
                        .api_key
                        .as_ref()
                        .is_none_or(|key| credit.api_key_id != key.id)
            })
            || facts.target.as_ref().is_none_or(|target| {
                dispatch.rating.components().first().is_none_or(|owner| {
                    owner.identity.model_version_id != target.model.version_id
                        || owner.identity.model_id != target.model.id
                        || owner.identity.provider_id != target.provider.id
                })
            })
        {
            return Err("native pricing differs from the authenticated request/target".into());
        }
        Some(dispatch.request)
    } else {
        None
    };
    let normalized_usage = capture.usage;
    let rated = rate_request(normalized_usage, pricing.as_deref())?;
    let record_id = id(record_id)?;
    let record = RequestRecordFact {
        request_source: capture.request_source,
        upstream_request_sent_after_ms: facts.timing.upstream_request_sent_after_ms,
        record_id,
        request_id: facts.request_id.clone(),
        client_request_id: facts.client_request_id,
        user_id: id(identity.user_id())?,
        api_key_id: facts.api_key.as_ref().map(|key| id(key.id)).transpose()?,
        api_key_credential_id: facts
            .api_key
            .as_ref()
            .map(|key| id(key.credential_id))
            .transpose()?,
        logical_model_id: facts.logical_model.as_ref().map(|m| id(m.id)).transpose()?,
        logical_model_version_id: facts
            .logical_model
            .as_ref()
            .map(|m| id(m.version_id))
            .transpose()?,
        model_id: facts.target.as_ref().map(|t| id(t.model.id)).transpose()?,
        model_version_id: facts
            .target
            .as_ref()
            .map(|t| id(t.model.version_id))
            .transpose()?,
        provider_id: facts
            .target
            .as_ref()
            .map(|t| id(t.provider.id))
            .transpose()?,
        provider_version_id: facts
            .target
            .as_ref()
            .map(|t| id(t.provider.version_id))
            .transpose()?,
        provider_credential_id: channel
            .and_then(|c| c.provider_credential())
            .map(|c| id(c.id()))
            .transpose()?,
        api_id: channel.map(|c| c.identity().api().api_id),
        requested_model_name: facts.requested_model_name,
        resolved_patch_suffix: facts.resolved_patch_suffix,
        upstream_reported_model: None,
        operation: facts.operation,
        downstream_protocol: facts.downstream_protocol,
        status: facts.outcome.status,
        visibility: facts.outcome.visibility,
        error_code: facts.outcome.error.as_ref().map(|e| e.code),
        upstream_outcome: facts.upstream_outcome,
        actual_response_mode: facts.actual_response_mode,
        upstream_http_status: facts.upstream.as_ref().and_then(|u| u.http_status),
        received_at: facts.timing.received_at,
        persisted_at,
        total_duration_ms: facts.timing.total_duration_ms,
    };
    let error = facts.outcome.error.as_ref();
    let detail = RequestDetail {
        terminal_stage: terminal_stage(dispatched, facts.outcome.stage),
        client_ip: facts.client_ip,
        downstream_http_status: facts.downstream_http_status,
        error_http_status: error.map(|e| e.http_status),
        timeout_phase: error.and_then(|e| e.timeout_phase),
        retry_after_seconds: error
            .and_then(|e| e.retry_after_seconds)
            .map(|n| u32::try_from(n).map_err(|_| "retry hint exceeds native range"))
            .transpose()?,
        downstream_url: capture.downstream_url,
        error_summary: error.map(|e| e.summary().to_owned()),
        error_summary_original_bytes: error
            .filter(|e| e.summary_truncated())
            .map(|e| {
                i64::try_from(e.summary_original_bytes())
                    .map_err(|_| "error size exceeds range")
                    .and_then(|v| Nonnegative::try_new(v).map_err(|_| "error size exceeds range"))
            })
            .transpose()?,
        upstream_request_sent_at: facts.timing.upstream_request_sent_at,
        upstream_response_headers_after_ms: facts.timing.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: facts.timing.upstream_first_body_chunk_after_ms,
        max_upstream_response_idle_ms: facts.timing.max_upstream_response_idle_ms,
        request_contract: channel
            .map(|c| c.identity().request_contract())
            .or_else(|| capture.patch.as_ref().map(|(contract, _)| *contract)),
        selection_reason: channel.map(|c| c.selection_reason()),
        actual_upstream_method: facts.upstream.as_ref().and_then(|u| u.method.clone()),
        actual_upstream_url: capture.upstream_url,
        producer_profile: capture.producer_profile,
        patch: capture.patch.map(|(_, patch)| patch),
    };
    let mut data = rated.request_data(
        record_id,
        facts.timing.first_response_body_after_ms,
        (facts.actual_response_mode == ActualResponseMode::Streaming)
            .then_some(facts.timing.first_token_after_ms)
            .flatten(),
        detail,
    );
    data.request_transform_status = capture.request_transform_status;
    data.response_transform_status = capture.response_transform_status;
    data.diagnostic_json = sanitize_diagnostic(&record.request_id, capture.diagnostic);
    let tools = rated.tool_rows(record_id);
    let artifacts = artifacts
        .into_iter()
        .map(|capture| RequestArtifactFact::from_capture(record_id, &record.request_id, &capture))
        .collect::<Result<Vec<_>, EvidenceError>>()?;
    let mut terminal_input = TerminalRecordInput {
        record,
        data,
        tools,
        artifacts,
    };
    if terminal_input.data.diagnostic_json.is_some()
        && terminal_codec().encode(&terminal_input).is_err()
    {
        warn_diagnostic(&terminal_input.record.request_id, "encoding_failed");
        terminal_input.data.diagnostic_json = None;
    }
    let terminal = TerminalRecord::try_new(terminal_input)?;
    let sensitive = sensitive_content_summary
        .as_ref()
        .map(cyder_database::sensitive_content::PreparedSensitiveContentSummary::try_new)
        .transpose()
        .map_err(|_| "invalid native sensitive content summary")?;
    Ok(TerminalRequestInput::new(
        terminal, rated, pricing, sensitive,
    ))
}
