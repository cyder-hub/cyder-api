//! Native terminal capture. This boundary performs no database or upstream I/O.
use cyder_domain::{
    cost::rating::v22::{FrozenRequestPricingV22, rate_request_v22},
    enums::{ActualResponseMode, ExecutionStage},
    request_evidence::{ArtifactInitialManifestV4, RequestRecordInput, v22::*},
    usage::{v2::UsageProducerProfileV2, v22::NormalizedRequestUsageV22},
    user::UserIdentity,
};

#[derive(Debug, thiserror::Error)]
pub(crate) enum NativeTerminalErrorV22 {
    #[error("{0}")]
    Context(&'static str),
    #[error(transparent)]
    Evidence(#[from] EvidenceV22Error),
    #[error(transparent)]
    Pricing(#[from] cyder_domain::cost::rating::v22::PricingV22Error),
}
impl From<&'static str> for NativeTerminalErrorV22 {
    fn from(value: &'static str) -> Self {
        Self::Context(value)
    }
}
impl NativeTerminalErrorV22 {
    pub(crate) fn category(&self) -> super::EvidenceErrorCategory {
        match self {
            Self::Pricing(
                cyder_domain::cost::rating::v22::PricingV22Error::UnrepresentableSummary,
            ) => super::EvidenceErrorCategory::Invariant,
            _ => super::EvidenceErrorCategory::Validation,
        }
    }
}

#[cfg(test)]
mod money_tests;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub(crate) struct NativeCaptureV22 {
    pub(crate) downstream_url: Option<CapturedUrlV22>,
    pub(crate) upstream_url: Option<CapturedUrlV22>,
    pub(crate) patch: Option<PatchV22>,
    pub(crate) usage: NormalizedRequestUsageV22,
    pub(crate) producer_profile: Option<UsageProducerProfileV2>,
}

/// The Writer and capture sink share the database-owned immutable input.
pub(crate) type NativeTerminalInputV22 = cyder_database::terminal_v22::TerminalRequestInputV22;

fn id(value: i64) -> Result<FactIdV22, &'static str> {
    FactIdV22::try_new(value).map_err(|_| "invalid captured historical identity")
}
fn amount(value: Option<i64>) -> Result<Option<NonnegativeV22>, &'static str> {
    value
        .map(NonnegativeV22::try_new)
        .transpose()
        .map_err(|_| "invalid native money summary")
}

pub(crate) fn terminal_stage_v22(dispatched: bool, stage: ExecutionStage) -> TerminalStageV22 {
    if !dispatched {
        return match stage {
            ExecutionStage::Receive | ExecutionStage::Authentication => TerminalStageV22::Admission,
            ExecutionStage::Parse => TerminalStageV22::Parse,
            _ => TerminalStageV22::PreDispatch,
        };
    }
    match stage {
        ExecutionStage::DownstreamSend => TerminalStageV22::DownstreamDelivery,
        ExecutionStage::Transform => TerminalStageV22::Transform,
        _ => TerminalStageV22::Upstream,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_terminal_input_v22(
    record_id: i64,
    persisted_at: i64,
    identity: UserIdentity,
    facts: RequestRecordInput,
    capture: NativeCaptureV22,
    dispatch: Option<super::dispatch_pricing::FrozenEvidencePricing>,
    artifacts: Vec<ArtifactInitialManifestV4>,
    diagnostic_context: Option<cyder_domain::model_diagnostics::DiagnosticRequestContext>,
    sensitive_content_summary: Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
) -> Result<NativeTerminalInputV22, NativeTerminalErrorV22> {
    let dispatched = facts.timing.upstream_request_sent_after_ms.is_some();
    let channel = facts.target.as_ref().and_then(|t| t.channel_api.as_ref());
    if let Some(context) = &diagnostic_context {
        if context.request_id() != &facts.request_id
            || context.selection().operation() != facts.operation
            || context.selection().is_stream()
                != (facts.stream_mode == cyder_domain::enums::RequestStreamMode::Streaming)
            || channel.is_some_and(|c| c.diagnostic_selection() != Some(context.selection()))
        {
            return Err("diagnostic context does not match native request facts".into());
        }
    } else if channel.is_some_and(|c| {
        c.selection_reason()
            == cyder_domain::request_evidence::ChannelApiSelectionReason::AdminDiagnostic
    }) {
        return Err("native diagnostic selection lacks its request context".into());
    }
    let pricing = if dispatched {
        let dispatch = dispatch.ok_or("native dispatched request is missing pricing")?;
        let super::dispatch_pricing::FrozenEvidencePricing::NativeV22(dispatch) = dispatch else {
            return Err("historical pricing cannot enter a native V22 terminal".into());
        };
        if dispatch.rating.request_id() != facts.request_id.as_str()
            || dispatch.credit.as_ref().is_some_and(|credit| {
                credit.user_id != identity.user_id() || credit.api_key_id != facts.api_key.id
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
    let rated = rate_request_v22(normalized_usage.clone(), pricing.as_deref())?;
    let money = &rated.money;
    let record_id = id(record_id)?;
    let record = RequestRecordV22 {
        record_id,
        request_id: facts.request_id.clone(),
        client_request_id: facts.client_request_id,
        user_id: id(identity.user_id())?,
        api_key_id: id(facts.api_key.id)?,
        api_key_credential_id: id(facts.api_key.credential_id)?,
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
    let detail = DetailV22 {
        terminal_stage: terminal_stage_v22(dispatched, facts.outcome.stage),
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
                    .and_then(|v| {
                        NonnegativeV22::try_new(v).map_err(|_| "error size exceeds range")
                    })
            })
            .transpose()?,
        upstream_request_sent_at: facts.timing.upstream_request_sent_at,
        upstream_response_headers_after_ms: facts.timing.upstream_response_headers_after_ms,
        upstream_first_body_chunk_after_ms: facts.timing.upstream_first_body_chunk_after_ms,
        max_upstream_response_idle_ms: facts.timing.max_upstream_response_idle_ms,
        request_contract: channel.map(|c| c.identity().request_contract()),
        rules_version: channel.map(|c| c.identity().rules_version().0),
        selection_reason: channel.map(|c| c.selection_reason()),
        actual_upstream_method: facts.upstream.as_ref().and_then(|u| u.method.clone()),
        actual_upstream_url: capture.upstream_url,
        producer_profile: capture.producer_profile,
        patch: capture.patch,
    };
    let usage = &rated.usage_summary;
    let data = RequestRecordDataV22 {
        request_record_id: record_id,
        record_format_version: RECORD_FORMAT_VERSION_V22,
        upstream_request_sent_after_ms: facts.timing.upstream_request_sent_after_ms,
        first_response_body_after_ms: facts.timing.first_response_body_after_ms,
        first_token_after_ms: (facts.actual_response_mode == ActualResponseMode::Streaming)
            .then_some(facts.timing.first_token_after_ms)
            .flatten(),
        usage_status: usage.usage_status,
        known_token_lower_bound: usage.known_token_lower_bound,
        known_input_tokens: usage.known_input_tokens,
        known_cache_read_input_tokens: usage.known_cache_read_input_tokens,
        known_output_tokens: usage.known_output_tokens,
        known_input_images: usage.known_input_images,
        known_output_images: usage.known_output_images,
        primary_output_tokens: usage.primary_output_tokens,
        pricing_currency_code: money.pricing_currency_code,
        wallet_currency_code: money.wallet_currency_code,
        pricing_amount_picos: amount(money.pricing_amount_picos)?,
        cost_amount_picos: amount(money.cost_amount_picos)?,
        wallet_amount_picos: NonnegativeV22::try_new(money.wallet_amount_picos)
            .map_err(|_| "invalid debit")?,
        pricing_usd_amount_picos: amount(money.pricing_usd_amount_picos)?,
        cost_usd_amount_picos: amount(money.cost_usd_amount_picos)?,
        wallet_usd_amount_picos: amount(money.wallet_usd_amount_picos)?,
        pricing_status: money.pricing_status,
        cost_status: money.cost_status,
        wallet_settlement_status: money.wallet_settlement_status,
        has_pricing_adjustment: money.has_pricing_adjustment,
        primary_pricing_issue_flags: money.primary_pricing_issue_flags,
        detail_json: detail,
        billing_json: rated.billing,
    };
    let tool = rated
        .tool
        .map(|t| {
            Ok::<_, &'static str>(RequestRecordToolV22 {
                request_record_id: record_id,
                tool_model_version_id: t.tool_model_version_id,
                tool_pricing_usd_amount_picos: amount(t.tool_pricing_usd_amount_picos)?,
                tool_cost_usd_amount_picos: amount(t.tool_cost_usd_amount_picos)?,
                tool_wallet_usd_amount_picos: amount(t.tool_wallet_usd_amount_picos)?,
                primary_pricing_status: t.primary_pricing_status,
                tool_pricing_status: t.tool_pricing_status,
                primary_cost_status: t.primary_cost_status,
                tool_cost_status: t.tool_cost_status,
                primary_wallet_settlement_status: t.primary_wallet_settlement_status,
                tool_wallet_settlement_status: t.tool_wallet_settlement_status,
                tool_pricing_issue_flags: t.tool_pricing_issue_flags,
            })
        })
        .transpose()?;
    let artifacts = artifacts
        .into_iter()
        .map(|capture| RequestArtifactV22::from_capture(record_id, &record.request_id, &capture))
        .collect::<Result<Vec<_>, EvidenceV22Error>>()?;
    let terminal = TerminalRecordV22::try_new(TerminalRecordInputV22 {
        record,
        data,
        tool,
        artifacts,
    })?;
    let diagnostic = diagnostic_context
        .as_ref()
        .map(|context| {
            cyder_database::model_diagnostics::PreparedRequestDiagnosticContextV1::try_new(
                context,
                persisted_at,
            )
        })
        .transpose()
        .map_err(|_| "invalid native formal diagnostic context")?;
    let sensitive = sensitive_content_summary
        .as_ref()
        .map(cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1::try_new)
        .transpose()
        .map_err(|_| "invalid native sensitive content summary")?;
    Ok(NativeTerminalInputV22::new(
        terminal,
        normalized_usage,
        pricing,
        diagnostic,
        sensitive,
    ))
}
