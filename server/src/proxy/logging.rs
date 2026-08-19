use std::sync::Arc;

use reqwest::StatusCode;

use crate::{
    cost::{CostLedger, CostRatingContext, CostSnapshot, UsageNormalization, rate_cost},
    proxy::{
        ExecutionStage, ResponseVisibility,
        request_context::{ProxyRequestContext, RequestId},
        runtime::transport::timing::TransportTimingState,
    },
    schema::enum_def::{DownstreamProtocol, ModelKind, UpstreamProfileType, UpstreamProtocol},
    service::{
        app_state::AppState,
        cache::types::{CacheApiKey, CacheCostCatalogVersion, CacheModel, CacheUpstreamSource},
        provider_http::normalize_provider_base_url,
        request_evidence::{CostSummary, RequestEvidenceHandle, TransformSegmentV2, UsageSummary},
        runtime::ApiKeyCompletionDelta,
        transform::{TransformFailure, TransformOutcomeSummary, TransformSeverity},
    },
    utils::{ID_GENERATOR, usage::UsageInfo},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RequestEvidenceStatus {
    #[default]
    Pending,
    Success,
    Error,
    Cancelled,
}

#[derive(Debug, Clone)]
pub(crate) struct RequestEvidenceContext {
    pub(crate) evidence: RequestEvidenceHandle,
    pub id: i64,
    pub request_id: RequestId,
    pub api_key_id: i64,
    pub source_id: i64,
    pub source_profile_type: UpstreamProfileType,
    pub source_base_url: Option<String>,
    pub provider_api_key_id: Option<i64>,
    pub base_requested_model_name: String,
    pub resolved_patch_suffix: Option<String>,
    pub model_kind: crate::schema::enum_def::ModelKind,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: UpstreamProtocol,
    pub request_received_at: i64,
    pub completed_at: Option<i64>,
    pub request_url: Option<String>,
    pub llm_status: Option<StatusCode>,
    pub is_stream: bool,
    pub(crate) transport_timing: Option<TransportTimingState>,
    pub usage: Option<UsageInfo>,
    pub usage_normalization: Option<UsageNormalization>,
    pub cost_catalog_id: Option<i64>,
    pub cost_catalog_version: Option<CacheCostCatalogVersion>,
    pub overall_status: RequestEvidenceStatus,
    pub final_error_code: Option<String>,
    pub final_error_message: Option<String>,
    pub final_error_stage: Option<ExecutionStage>,
    pub response_visibility: ResponseVisibility,
    pub(crate) terminal_error: Option<crate::proxy::ProxyError>,
}

impl RequestEvidenceContext {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api_key: &CacheApiKey,
        model: &CacheModel,
        source: &CacheUpstreamSource,
        provider_api_key_id: Option<i64>,
        requested_model_name: &str,
        request_context: &ProxyRequestContext,
        downstream_protocol: DownstreamProtocol,
        upstream_protocol: UpstreamProtocol,
    ) -> Self {
        Self {
            evidence: request_context
                .evidence()
                .expect("authenticated request evidence should be attached"),
            id: ID_GENERATOR.generate_id(),
            request_id: request_context.request_id.clone(),
            api_key_id: api_key.id,
            source_id: source.id,
            source_profile_type: source.profile_type,
            source_base_url: None,
            provider_api_key_id,
            base_requested_model_name: requested_model_name.to_string(),
            resolved_patch_suffix: None,
            model_kind: model.model_kind,
            downstream_protocol,
            upstream_protocol,
            request_received_at: request_context.received_at_ms,
            completed_at: None,
            request_url: None,
            llm_status: None,
            is_stream: false,
            transport_timing: None,
            usage: None,
            usage_normalization: None,
            cost_catalog_id: model.cost_catalog_id,
            cost_catalog_version: None,
            overall_status: RequestEvidenceStatus::Pending,
            final_error_code: None,
            final_error_message: None,
            final_error_stage: None,
            response_visibility: request_context.response_visibility.current(),
            terminal_error: None,
        }
    }

    pub(crate) fn attach_transport_timing(&mut self, timing: TransportTimingState) {
        self.transport_timing = Some(timing);
    }

    pub(super) fn set_model_resolution_trace(
        &mut self,
        base_requested_model_name: &str,
        resolved_patch_suffix: Option<&str>,
    ) {
        self.base_requested_model_name = base_requested_model_name.to_string();
        self.resolved_patch_suffix = resolved_patch_suffix.map(str::to_string);
    }

    pub(crate) fn set_source_base_url_snapshot(&mut self, normalized_base_url: &str) {
        self.source_base_url = safe_source_base_url_snapshot(normalized_base_url);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TransformSummaryLogFields {
    segment: &'static str,
    request_id: String,
    downstream_protocol: &'static str,
    upstream_protocol: &'static str,
    total_fact_count: u64,
    internal_retained_count: usize,
    internal_dropped_count: u64,
    issue_group_retained_count: usize,
    issue_omitted_fact_count: u64,
    omitted_fatal_issue_fact_count: u64,
    omitted_reject_issue_fact_count: u64,
    omitted_major_loss_issue_fact_count: u64,
    omitted_observation_degraded_issue_fact_count: u64,
    omitted_minor_loss_issue_fact_count: u64,
    highest_outcome: &'static str,
}

#[derive(Debug, Clone, Copy)]
struct TransformLogIdentity<'a> {
    request_id: &'a str,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
}

impl<'a> From<&'a RequestEvidenceContext> for TransformLogIdentity<'a> {
    fn from(context: &'a RequestEvidenceContext) -> Self {
        Self {
            request_id: context.request_id.as_str(),
            downstream_protocol: context.downstream_protocol,
            upstream_protocol: context.upstream_protocol,
        }
    }
}

fn transform_summary_log_fields(
    segment: TransformSegmentV2,
    identity: TransformLogIdentity<'_>,
    summary: &TransformOutcomeSummary,
) -> TransformSummaryLogFields {
    TransformSummaryLogFields {
        segment: segment.as_str(),
        request_id: identity.request_id.to_string(),
        downstream_protocol: downstream_protocol_name(identity.downstream_protocol),
        upstream_protocol: upstream_protocol_name(identity.upstream_protocol),
        total_fact_count: summary.total_fact_count,
        internal_retained_count: summary.facts.len(),
        internal_dropped_count: summary.dropped_diagnostic_count,
        issue_group_retained_count: summary.issue_group_retained_count(),
        issue_omitted_fact_count: summary.issue_omissions.total(),
        omitted_fatal_issue_fact_count: summary.issue_omissions.fatal,
        omitted_reject_issue_fact_count: summary.issue_omissions.reject,
        omitted_major_loss_issue_fact_count: summary.issue_omissions.major_loss,
        omitted_observation_degraded_issue_fact_count: summary.issue_omissions.observation_degraded,
        omitted_minor_loss_issue_fact_count: summary.issue_omissions.minor_loss,
        highest_outcome: summary
            .highest_outcome()
            .map(|outcome| outcome.as_str())
            .unwrap_or("none"),
    }
}

fn downstream_protocol_name(protocol: DownstreamProtocol) -> &'static str {
    match protocol {
        DownstreamProtocol::Openai => "openai",
        DownstreamProtocol::Responses => "responses",
        DownstreamProtocol::Anthropic => "anthropic",
        DownstreamProtocol::Gemini => "gemini",
    }
}

fn upstream_protocol_name(protocol: UpstreamProtocol) -> &'static str {
    match protocol {
        UpstreamProtocol::Openai => "openai",
        UpstreamProtocol::Responses => "responses",
        UpstreamProtocol::Anthropic => "anthropic",
        UpstreamProtocol::Gemini => "gemini",
    }
}

fn upstream_profile_type_name(profile_type: UpstreamProfileType) -> &'static str {
    match profile_type {
        UpstreamProfileType::Openai => "openai",
        UpstreamProfileType::OpenaiCompatible => "openai_compatible",
        UpstreamProfileType::Gemini => "gemini",
        UpstreamProfileType::Vertex => "vertex",
        UpstreamProfileType::Anthropic => "anthropic",
        UpstreamProfileType::Responses => "responses",
        UpstreamProfileType::GeminiOpenai => "gemini_openai",
    }
}

fn model_kind_name(model_kind: ModelKind) -> &'static str {
    match model_kind {
        ModelKind::Chat => "chat",
        ModelKind::Embedding => "embedding",
        ModelKind::Rerank => "rerank",
    }
}

fn transform_summary_event_fields(
    fields: &TransformSummaryLogFields,
) -> Vec<(&'static str, Option<String>)> {
    vec![
        ("request_id", Some(fields.request_id.clone())),
        ("segment", Some(fields.segment.to_string())),
        (
            "downstream_protocol",
            Some(fields.downstream_protocol.to_string()),
        ),
        (
            "upstream_protocol",
            Some(fields.upstream_protocol.to_string()),
        ),
        (
            "total_fact_count",
            Some(fields.total_fact_count.to_string()),
        ),
        (
            "internal_retained_count",
            Some(fields.internal_retained_count.to_string()),
        ),
        (
            "internal_dropped_count",
            Some(fields.internal_dropped_count.to_string()),
        ),
        (
            "issue_group_retained_count",
            Some(fields.issue_group_retained_count.to_string()),
        ),
        (
            "issue_omitted_fact_count",
            Some(fields.issue_omitted_fact_count.to_string()),
        ),
        (
            "omitted_fatal_issue_fact_count",
            Some(fields.omitted_fatal_issue_fact_count.to_string()),
        ),
        (
            "omitted_reject_issue_fact_count",
            Some(fields.omitted_reject_issue_fact_count.to_string()),
        ),
        (
            "omitted_major_loss_issue_fact_count",
            Some(fields.omitted_major_loss_issue_fact_count.to_string()),
        ),
        (
            "omitted_observation_degraded_issue_fact_count",
            Some(
                fields
                    .omitted_observation_degraded_issue_fact_count
                    .to_string(),
            ),
        ),
        (
            "omitted_minor_loss_issue_fact_count",
            Some(fields.omitted_minor_loss_issue_fact_count.to_string()),
        ),
        ("highest_outcome", Some(fields.highest_outcome.to_string())),
    ]
}

fn transform_summary_log_level(
    summary: &TransformOutcomeSummary,
) -> crate::logging::StructuredEventLevel {
    match summary.max_severity.unwrap_or(TransformSeverity::Debug) {
        TransformSeverity::Debug => crate::logging::StructuredEventLevel::Debug,
        TransformSeverity::Warning => crate::logging::StructuredEventLevel::Warning,
        TransformSeverity::Error => crate::logging::StructuredEventLevel::Error,
    }
}

fn transform_failure_log_level(
    origin: crate::service::transform::TransformFailureOrigin,
) -> crate::logging::StructuredEventLevel {
    match origin {
        crate::service::transform::TransformFailureOrigin::DownstreamInput
        | crate::service::transform::TransformFailureOrigin::TargetCapability => {
            crate::logging::StructuredEventLevel::Debug
        }
        crate::service::transform::TransformFailureOrigin::UpstreamPayload
        | crate::service::transform::TransformFailureOrigin::TargetEncoding
        | crate::service::transform::TransformFailureOrigin::InternalInvariant => {
            crate::logging::StructuredEventLevel::Error
        }
    }
}

fn transform_failure_event_fields(
    fields: &TransformSummaryLogFields,
    failure: &TransformFailure,
) -> Vec<(&'static str, Option<String>)> {
    let mut event_fields = transform_summary_event_fields(fields);
    event_fields.extend([
        ("failure_origin", Some(failure.origin.as_str().to_string())),
        ("failure_phase", Some(failure.phase.as_str().to_string())),
        (
            "semantic_unit",
            Some(failure.semantic_unit.as_str().to_string()),
        ),
        (
            "reason_code",
            Some(failure.reason_code.as_str().to_string()),
        ),
    ]);
    event_fields
}

pub(in crate::proxy) fn log_transform_summary(
    segment: TransformSegmentV2,
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
) {
    let fields = transform_summary_log_fields(segment, context.into(), summary);
    let event_fields = transform_summary_event_fields(&fields);
    let level = transform_summary_log_level(summary);
    crate::logging::log_structured_event(level, "proxy.transform_summary", &event_fields);
}

pub(in crate::proxy) fn log_transform_failure(
    segment: TransformSegmentV2,
    context: &RequestEvidenceContext,
    failure: &TransformFailure,
) {
    let fields = transform_summary_log_fields(segment, context.into(), &failure.summary);
    let event_fields = transform_failure_event_fields(&fields, failure);
    let level = transform_failure_log_level(failure.origin);
    crate::logging::log_structured_event(level, "proxy.transform_failure", &event_fields);
}

pub(in crate::proxy) fn log_upstream_usage_missing(
    context: &RequestEvidenceContext,
    model: &str,
    status_code: StatusCode,
) {
    crate::warn_event!(
        "proxy.upstream_usage_missing",
        request_id = &context.request_id,
        log_id = context.id,
        source_id = context.source_id,
        source_profile_type = upstream_profile_type_name(context.source_profile_type),
        model_kind = model_kind_name(context.model_kind),
        downstream_protocol = downstream_protocol_name(context.downstream_protocol),
        upstream_protocol = upstream_protocol_name(context.upstream_protocol),
        model = model,
        status_code = status_code.as_u16(),
    );
}

pub(in crate::proxy) fn log_usage_normalization_warnings(
    context: &RequestEvidenceContext,
    model: &str,
    status_code: StatusCode,
) {
    let Some(normalization) = context
        .usage_normalization
        .as_ref()
        .filter(|normalization| !normalization.warnings.is_empty())
    else {
        return;
    };
    crate::warn_event!(
        "proxy.usage_normalization_warning",
        request_id = &context.request_id,
        log_id = context.id,
        source_id = context.source_id,
        source_profile_type = upstream_profile_type_name(context.source_profile_type),
        model_kind = model_kind_name(context.model_kind),
        upstream_protocol = upstream_protocol_name(context.upstream_protocol),
        model = model,
        status_code = status_code.as_u16(),
        warning_count = normalization.warnings.len(),
        reported_total_mismatch = normalization
            .warnings
            .iter()
            .any(|warning| warning.starts_with("reported total_tokens ")),
        component_total_conflict = normalization
            .warnings
            .iter()
            .any(|warning| warning.contains("subcomponents exceeded total tokens")),
    );
}

fn safe_source_base_url_snapshot(base_url: &str) -> Option<String> {
    normalize_provider_base_url(base_url).ok()
}

fn total_tokens_for_context(context: &RequestEvidenceContext) -> i64 {
    context
        .usage_normalization
        .as_ref()
        .map(UsageNormalization::normalized_total_tokens)
        .or_else(|| {
            context
                .usage
                .as_ref()
                .map(|usage| i64::from(usage.total_tokens))
        })
        .unwrap_or_default()
}

pub(super) fn completion_delta_from_evidence_context(
    context: &RequestEvidenceContext,
) -> ApiKeyCompletionDelta {
    let cost = build_cost_outcome(context);
    ApiKeyCompletionDelta {
        api_key_id: context.api_key_id,
        occurred_at: context.completed_at.unwrap_or(context.request_received_at),
        total_tokens: total_tokens_for_context(context),
        billed_amount_nanos: cost.estimated_cost_nanos.unwrap_or_default(),
        billed_currency: cost.estimated_cost_currency,
    }
}

pub(super) async fn record_request_completion(
    app_state: &Arc<AppState>,
    context: RequestEvidenceContext,
) {
    if let Err(err) = app_state
        .api_key_governance
        .record_api_key_completion(&completion_delta_from_evidence_context(&context))
        .await
    {
        crate::error_event!(
            "logging.api_key_completion_record_failed",
            request_id = &context.request_id,
            log_id = context.id,
            api_key_id = context.api_key_id,
            error = err,
        );
    }
}

#[derive(Default)]
struct CostOutcome {
    estimated_cost_nanos: Option<i64>,
    estimated_cost_currency: Option<String>,
    snapshot: Option<CostSnapshot>,
}

pub(super) fn request_evidence_summaries(
    context: &RequestEvidenceContext,
) -> (Option<UsageSummary>, Option<CostSummary>) {
    if context.overall_status != RequestEvidenceStatus::Success {
        return (None, None);
    }

    let usage_summary = context
        .usage_normalization
        .as_ref()
        .and_then(usage_summary_from_normalization);
    let cost_summary = build_cost_outcome(context)
        .snapshot
        .map(|snapshot| CostSummary {
            estimated_cost_nanos: snapshot.total_cost_nanos,
            estimated_cost_currency: snapshot.currency.clone(),
            cost_catalog_id: snapshot.cost_catalog_id,
            cost_catalog_version_id: snapshot.cost_catalog_version_id,
            snapshot,
        });
    (usage_summary, cost_summary)
}

fn usage_summary_from_normalization(normalization: &UsageNormalization) -> Option<UsageSummary> {
    let summary = UsageSummary {
        total_input_tokens: normalization.total_input_tokens,
        total_output_tokens: normalization.total_output_tokens,
        input_text_tokens: normalization.input_text_tokens,
        output_text_tokens: normalization.output_text_tokens,
        input_image_tokens: normalization.input_image_tokens,
        output_image_tokens: normalization.output_image_tokens,
        cache_read_tokens: normalization.cache_read_tokens,
        cache_write_tokens: normalization.cache_write_tokens,
        reasoning_tokens: normalization.reasoning_tokens,
        total_tokens: normalization.normalized_total_tokens(),
    };
    [
        summary.total_input_tokens,
        summary.total_output_tokens,
        summary.input_text_tokens,
        summary.output_text_tokens,
        summary.input_image_tokens,
        summary.output_image_tokens,
        summary.cache_read_tokens,
        summary.cache_write_tokens,
        summary.reasoning_tokens,
        summary.total_tokens,
    ]
    .into_iter()
    .all(|value| value >= 0)
    .then_some(summary)
}

fn build_cost_outcome(context: &RequestEvidenceContext) -> CostOutcome {
    let Some(version) = context.cost_catalog_version.as_ref() else {
        return CostOutcome::default();
    };
    if context.overall_status != RequestEvidenceStatus::Success {
        return CostOutcome::default();
    }
    let normalization = context.usage_normalization.as_ref();
    let ledger = CostLedger::for_successful_invocation(normalization);
    let snapshot = match rate_cost(
        &ledger,
        &CostRatingContext {
            total_input_tokens: normalization
                .map(|usage| usage.total_input_tokens)
                .unwrap_or_default(),
        },
        version,
    ) {
        Ok(rating) => {
            let mut warnings = normalization
                .map(|usage| usage.warnings.clone())
                .unwrap_or_default();
            warnings.extend(rating.warnings);
            CostSnapshot {
                schema_version: crate::cost::COST_SNAPSHOT_SCHEMA_VERSION_V1,
                cost_catalog_id: version.catalog_id,
                cost_catalog_version_id: version.id,
                total_cost_nanos: rating.total_cost_nanos,
                currency: rating.currency,
                detail_lines: rating.detail_lines,
                unmatched_items: rating.unmatched_items,
                warnings,
            }
        }
        Err(err) => CostSnapshot {
            schema_version: crate::cost::COST_SNAPSHOT_SCHEMA_VERSION_V1,
            cost_catalog_id: version.catalog_id,
            cost_catalog_version_id: version.id,
            total_cost_nanos: 0,
            currency: version.currency.clone(),
            detail_lines: vec![],
            unmatched_items: vec![],
            warnings: vec![format!("cost rating failed: {err:?}")],
        },
    };
    CostOutcome {
        estimated_cost_nanos: Some(snapshot.total_cost_nanos),
        estimated_cost_currency: Some(snapshot.currency.clone()),
        snapshot: Some(snapshot),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        logging::StructuredEventLevel,
        service::transform::{
            TransformAction, TransformDiagnosticCollector, TransformDiagnosticFact,
            TransformFailureOrigin, TransformOutcomeKind, TransformPhase, TransformReasonCode,
            TransformSafeSummary, TransformSemanticUnit, transform_failure,
        },
    };

    #[test]
    fn source_base_url_snapshot_is_normalized_and_rejects_secret_bearing_urls() {
        assert_eq!(
            safe_source_base_url_snapshot("  HTTPS://API.EXAMPLE.COM:443/v1///  ").as_deref(),
            Some("https://api.example.com/v1")
        );
        assert!(safe_source_base_url_snapshot("https://user:secret@api.example.com/v1").is_none());
        assert!(safe_source_base_url_snapshot("https://api.example.com/v1?key=secret").is_none());
        assert!(safe_source_base_url_snapshot("https://api.example.com/v1#secret").is_none());
    }

    #[test]
    fn transform_summary_log_uses_authoritative_segment_and_protocol_fields() {
        let summary = TransformOutcomeSummary::default();
        let fields = transform_summary_log_fields(
            TransformSegmentV2::NonStreamResponse,
            TransformLogIdentity {
                request_id: "req-safe",
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: UpstreamProtocol::Responses,
            },
            &summary,
        );

        assert_eq!(fields.request_id, "req-safe");
        assert_eq!(fields.segment, "NON_STREAM_RESPONSE");
        assert_eq!(fields.downstream_protocol, "openai");
        assert_eq!(fields.upstream_protocol, "responses");
    }

    #[test]
    fn transform_summary_log_is_bounded_aggregated_and_payload_free() {
        let mut collector = TransformDiagnosticCollector::default();
        for index in 0..35 {
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome: if index == 34 {
                    TransformOutcomeKind::ObservationDegraded
                } else {
                    TransformOutcomeKind::Passthrough
                },
                action: TransformAction::PassThrough,
                reason_code: TransformReasonCode::ObservationParseFailed,
                safe_summary: (index == 0).then(|| {
                    TransformSafeSummary::from_json(&serde_json::json!({
                        "secret": "must-not-appear",
                        "tool_arguments": {"private": true}
                    }))
                }),
            });
        }
        let summary = collector.into_summary();
        let fields = transform_summary_log_fields(
            TransformSegmentV2::NonStreamResponse,
            TransformLogIdentity {
                request_id: "req-safe",
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: UpstreamProtocol::Openai,
            },
            &summary,
        );
        let event_fields = transform_summary_event_fields(&fields);
        let rendered =
            crate::logging::render_structured_event("proxy.transform_summary", &event_fields);

        assert_eq!(fields.total_fact_count, 35);
        assert_eq!(fields.internal_retained_count, 32);
        assert_eq!(fields.internal_dropped_count, 3);
        assert_eq!(fields.issue_group_retained_count, 1);
        assert_eq!(fields.issue_omitted_fact_count, 0);
        assert_eq!(fields.highest_outcome, "observation_degraded");
        assert_eq!(
            event_fields
                .iter()
                .map(|(name, _)| *name)
                .collect::<Vec<_>>(),
            vec![
                "request_id",
                "segment",
                "downstream_protocol",
                "upstream_protocol",
                "total_fact_count",
                "internal_retained_count",
                "internal_dropped_count",
                "issue_group_retained_count",
                "issue_omitted_fact_count",
                "omitted_fatal_issue_fact_count",
                "omitted_reject_issue_fact_count",
                "omitted_major_loss_issue_fact_count",
                "omitted_observation_degraded_issue_fact_count",
                "omitted_minor_loss_issue_fact_count",
                "highest_outcome",
            ]
        );
        for forbidden in [
            "safe_summary",
            "sha256",
            "body",
            "header",
            "sse",
            "payload",
            "bytes",
            "must-not-appear",
            "tool_arguments",
            "private",
        ] {
            assert!(!rendered.contains(forbidden));
        }
    }

    #[test]
    fn transform_log_levels_follow_normal_degraded_fatal_and_expected_reject_matrix() {
        let summary_for = |outcome, action| {
            let mut collector = TransformDiagnosticCollector::default();
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseObserve,
                semantic_unit: TransformSemanticUnit::ResponseEnvelope,
                outcome,
                action,
                reason_code: TransformReasonCode::ObservationParseFailed,
                safe_summary: None,
            });
            collector.into_summary()
        };

        assert_eq!(
            transform_summary_log_level(&TransformOutcomeSummary::default()),
            StructuredEventLevel::Debug
        );
        assert_eq!(
            transform_summary_log_level(&summary_for(
                TransformOutcomeKind::Lossless,
                TransformAction::Send,
            )),
            StructuredEventLevel::Debug
        );
        for outcome in [
            TransformOutcomeKind::ControlledLossMinor,
            TransformOutcomeKind::ControlledLossMajor,
            TransformOutcomeKind::ObservationDegraded,
        ] {
            assert_eq!(
                transform_summary_log_level(&summary_for(outcome, TransformAction::Drop)),
                StructuredEventLevel::Warning
            );
        }
        assert_eq!(
            transform_summary_log_level(&summary_for(
                TransformOutcomeKind::FatalError,
                TransformAction::Terminate,
            )),
            StructuredEventLevel::Error
        );

        for origin in [
            TransformFailureOrigin::DownstreamInput,
            TransformFailureOrigin::TargetCapability,
        ] {
            assert_eq!(
                transform_failure_log_level(origin),
                StructuredEventLevel::Debug
            );
        }
        for origin in [
            TransformFailureOrigin::UpstreamPayload,
            TransformFailureOrigin::TargetEncoding,
            TransformFailureOrigin::InternalInvariant,
        ] {
            assert_eq!(
                transform_failure_log_level(origin),
                StructuredEventLevel::Error
            );
        }
    }

    #[test]
    fn transform_failure_log_adds_only_typed_failure_fields() {
        let failure = transform_failure(
            TransformFailureOrigin::UpstreamPayload,
            TransformPhase::ResponseDecode,
            TransformSemanticUnit::ResponseEnvelope,
            TransformReasonCode::InvalidProtocolShape,
            Some(TransformSafeSummary::from_json(&serde_json::json!({
                "secret": "must-not-appear"
            }))),
        );
        let fields = transform_summary_log_fields(
            TransformSegmentV2::NonStreamResponse,
            TransformLogIdentity {
                request_id: "req-safe",
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: UpstreamProtocol::Anthropic,
            },
            &failure.summary,
        );
        let event_fields = transform_failure_event_fields(&fields, &failure);
        let rendered =
            crate::logging::render_structured_event("proxy.transform_failure", &event_fields);

        assert_eq!(event_fields.len(), 19);
        for required in [
            "failure_origin",
            "failure_phase",
            "semantic_unit",
            "reason_code",
        ] {
            assert!(event_fields.iter().any(|(name, _)| *name == required));
        }
        assert!(rendered.contains("failure_origin=upstream_payload"));
        assert!(!rendered.contains("must-not-appear"));
        assert!(!rendered.contains("safe_summary"));
        assert!(!rendered.contains("sha256"));
    }
}
