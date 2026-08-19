use std::{collections::BTreeMap, sync::Arc};

use reqwest::StatusCode;

use crate::{
    cost::{CostLedger, CostRatingContext, CostSnapshot, UsageNormalization, rate_cost},
    proxy::{
        ExecutionStage, ResponseVisibility,
        request_context::{ProxyRequestContext, RequestId},
        runtime::route_resolver::SourceSelectionReason,
        runtime::transport::timing::TransportTimingState,
    },
    schema::enum_def::{DownstreamProtocol, ModelKind, UpstreamProfileType, UpstreamProtocol},
    service::{
        app_state::AppState,
        cache::types::{CacheApiKey, CacheCostCatalogVersion, CacheModel, CacheUpstreamSource},
        provider_http::normalize_provider_base_url,
        request_evidence::{CostSummary, RequestEvidenceHandle, UsageSummary},
        runtime::ApiKeyCompletionDelta,
        transform::{
            TransformAction, TransformFailure, TransformOutcomeKind, TransformOutcomeSummary,
            TransformSemanticUnit, TransformSeverity,
        },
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
    pub source_selection_reason: Option<String>,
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
        selection_reason: SourceSelectionReason,
    ) -> Self {
        Self {
            evidence: request_context
                .evidence()
                .expect("authenticated request evidence should be attached"),
            id: ID_GENERATOR.generate_id(),
            request_id: request_context.request_id.clone(),
            api_key_id: api_key.id,
            source_id: source.id,
            source_selection_reason: Some(selection_reason.as_key().to_string()),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::proxy) enum TransformLogStage {
    Request,
    Response,
    Stream,
}

impl TransformLogStage {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Response => "response",
            Self::Stream => "stream",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TransformSummaryLogFields {
    stage: &'static str,
    request_id: String,
    log_id: i64,
    source_id: i64,
    source_profile_type: &'static str,
    model_kind: &'static str,
    downstream_protocol: &'static str,
    upstream_protocol: &'static str,
    selection_reason: Option<String>,
    transform_applied: bool,
    total_fact_count: u64,
    retained_fact_count: usize,
    dropped_diagnostic_count: u64,
    max_severity: &'static str,
    outcome_counts: String,
    action_counts: String,
    semantic_counts: String,
    safe_summary_count: usize,
    safe_summary_bytes: usize,
    safe_summary_top_level_fields: usize,
    safe_summary_event_count: usize,
    safe_summary_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct TransformLogIdentity<'a> {
    request_id: &'a str,
    log_id: i64,
    source_id: i64,
    source_profile_type: UpstreamProfileType,
    model_kind: ModelKind,
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
    selection_reason: Option<&'a str>,
}

impl<'a> From<&'a RequestEvidenceContext> for TransformLogIdentity<'a> {
    fn from(context: &'a RequestEvidenceContext) -> Self {
        Self {
            request_id: context.request_id.as_str(),
            log_id: context.id,
            source_id: context.source_id,
            source_profile_type: context.source_profile_type,
            model_kind: context.model_kind,
            downstream_protocol: context.downstream_protocol,
            upstream_protocol: context.upstream_protocol,
            selection_reason: context.source_selection_reason.as_deref(),
        }
    }
}

fn transform_summary_log_fields(
    stage: TransformLogStage,
    identity: TransformLogIdentity<'_>,
    summary: &TransformOutcomeSummary,
) -> TransformSummaryLogFields {
    let safe_summaries = summary
        .facts
        .iter()
        .filter_map(|fact| fact.safe_summary.as_ref())
        .collect::<Vec<_>>();
    TransformSummaryLogFields {
        stage: stage.as_str(),
        request_id: identity.request_id.to_string(),
        log_id: identity.log_id,
        source_id: identity.source_id,
        source_profile_type: upstream_profile_type_name(identity.source_profile_type),
        model_kind: model_kind_name(identity.model_kind),
        downstream_protocol: downstream_protocol_name(identity.downstream_protocol),
        upstream_protocol: upstream_protocol_name(identity.upstream_protocol),
        selection_reason: identity.selection_reason.map(str::to_string),
        transform_applied: !protocols_share_wire(
            identity.downstream_protocol,
            identity.upstream_protocol,
        ),
        total_fact_count: summary.total_fact_count,
        retained_fact_count: summary.facts.len(),
        dropped_diagnostic_count: summary.dropped_diagnostic_count,
        max_severity: summary
            .max_severity
            .map(TransformSeverity::as_str)
            .unwrap_or("none"),
        outcome_counts: format_transform_counts(
            &summary.outcome_counts,
            |value: TransformOutcomeKind| value.as_str(),
        ),
        action_counts: format_transform_counts(&summary.action_counts, |value: TransformAction| {
            value.as_str()
        }),
        semantic_counts: format_transform_counts(
            &summary.semantic_counts,
            |value: TransformSemanticUnit| value.as_str(),
        ),
        safe_summary_count: safe_summaries.len(),
        safe_summary_bytes: safe_summaries
            .iter()
            .fold(0usize, |total, value| total.saturating_add(value.bytes)),
        safe_summary_top_level_fields: safe_summaries.iter().fold(0usize, |total, value| {
            total.saturating_add(value.top_level_field_count)
        }),
        safe_summary_event_count: safe_summaries.iter().fold(0usize, |total, value| {
            total.saturating_add(value.event_count)
        }),
        safe_summary_sha256: safe_summaries.first().map(|value| value.sha256.clone()),
    }
}

fn format_transform_counts<K: Copy + Ord>(
    counts: &BTreeMap<K, u64>,
    key: impl Fn(K) -> &'static str,
) -> String {
    counts
        .iter()
        .map(|(value, count)| format!("{}:{count}", key(*value)))
        .collect::<Vec<_>>()
        .join(",")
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

fn protocols_share_wire(
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> bool {
    matches!(
        (downstream_protocol, upstream_protocol),
        (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Responses, UpstreamProtocol::Responses)
            | (DownstreamProtocol::Anthropic, UpstreamProtocol::Anthropic)
            | (DownstreamProtocol::Gemini, UpstreamProtocol::Gemini)
    )
}

fn transform_summary_event_fields(
    fields: &TransformSummaryLogFields,
) -> Vec<(&'static str, Option<String>)> {
    vec![
        ("request_id", Some(fields.request_id.clone())),
        ("log_id", Some(fields.log_id.to_string())),
        ("source_id", Some(fields.source_id.to_string())),
        (
            "source_profile_type",
            Some(fields.source_profile_type.to_string()),
        ),
        ("model_kind", Some(fields.model_kind.to_string())),
        ("stage", Some(fields.stage.to_string())),
        (
            "downstream_protocol",
            Some(fields.downstream_protocol.to_string()),
        ),
        (
            "upstream_protocol",
            Some(fields.upstream_protocol.to_string()),
        ),
        ("selection_reason", fields.selection_reason.clone()),
        (
            "transform_applied",
            Some(fields.transform_applied.to_string()),
        ),
        (
            "total_fact_count",
            Some(fields.total_fact_count.to_string()),
        ),
        (
            "retained_fact_count",
            Some(fields.retained_fact_count.to_string()),
        ),
        (
            "dropped_diagnostic_count",
            Some(fields.dropped_diagnostic_count.to_string()),
        ),
        ("max_severity", Some(fields.max_severity.to_string())),
        ("outcome_counts", Some(fields.outcome_counts.clone())),
        ("action_counts", Some(fields.action_counts.clone())),
        ("semantic_counts", Some(fields.semantic_counts.clone())),
        (
            "safe_summary_count",
            Some(fields.safe_summary_count.to_string()),
        ),
        (
            "safe_summary_bytes",
            Some(fields.safe_summary_bytes.to_string()),
        ),
        (
            "safe_summary_top_level_fields",
            Some(fields.safe_summary_top_level_fields.to_string()),
        ),
        (
            "safe_summary_event_count",
            Some(fields.safe_summary_event_count.to_string()),
        ),
        ("safe_summary_sha256", fields.safe_summary_sha256.clone()),
    ]
}

pub(in crate::proxy) fn log_transform_summary(
    stage: TransformLogStage,
    context: &RequestEvidenceContext,
    summary: &TransformOutcomeSummary,
) {
    let fields = transform_summary_log_fields(stage, context.into(), summary);
    let event_fields = transform_summary_event_fields(&fields);
    let level = match summary.max_severity.unwrap_or(TransformSeverity::Debug) {
        TransformSeverity::Debug => crate::logging::StructuredEventLevel::Debug,
        TransformSeverity::Warning => crate::logging::StructuredEventLevel::Warning,
        TransformSeverity::Error => crate::logging::StructuredEventLevel::Error,
    };
    crate::logging::log_structured_event(level, "proxy.transform_summary", &event_fields);
}

pub(in crate::proxy) fn log_transform_failure(
    stage: TransformLogStage,
    context: &RequestEvidenceContext,
    failure: &TransformFailure,
) {
    let fields = transform_summary_log_fields(stage, context.into(), &failure.summary);
    let mut event_fields = transform_summary_event_fields(&fields);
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
    let level = match failure.origin {
        crate::service::transform::TransformFailureOrigin::DownstreamInput
        | crate::service::transform::TransformFailureOrigin::TargetCapability => {
            crate::logging::StructuredEventLevel::Debug
        }
        crate::service::transform::TransformFailureOrigin::UpstreamPayload
        | crate::service::transform::TransformFailureOrigin::TargetEncoding
        | crate::service::transform::TransformFailureOrigin::InternalInvariant => {
            crate::logging::StructuredEventLevel::Error
        }
    };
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
    use crate::service::transform::{
        TransformDiagnosticCollector, TransformDiagnosticFact, TransformPhase, TransformReasonCode,
        TransformSafeSummary,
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
    fn transform_summary_context_covers_all_selection_reasons_without_inferring_application() {
        let summary = TransformOutcomeSummary::default();
        for selection_reason in [
            "protocol_match",
            "provider_default_transform",
            "model_default_transform",
        ] {
            let fields = transform_summary_log_fields(
                TransformLogStage::Request,
                TransformLogIdentity {
                    request_id: "req-safe",
                    log_id: 41,
                    source_id: 42,
                    source_profile_type: UpstreamProfileType::Openai,
                    model_kind: ModelKind::Chat,
                    downstream_protocol: DownstreamProtocol::Openai,
                    upstream_protocol: UpstreamProtocol::Openai,
                    selection_reason: Some(selection_reason),
                },
                &summary,
            );
            assert_eq!(fields.selection_reason.as_deref(), Some(selection_reason));
            assert_eq!(fields.source_profile_type, "openai");
            assert_eq!(fields.model_kind, "chat");
            assert!(!fields.transform_applied);
        }

        let fields = transform_summary_log_fields(
            TransformLogStage::Response,
            TransformLogIdentity {
                request_id: "req-safe",
                log_id: 41,
                source_id: 42,
                source_profile_type: UpstreamProfileType::Responses,
                model_kind: ModelKind::Chat,
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: UpstreamProtocol::Responses,
                selection_reason: Some("protocol_match"),
            },
            &summary,
        );
        assert!(fields.transform_applied);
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
            TransformLogStage::Response,
            TransformLogIdentity {
                request_id: "req-safe",
                log_id: 41,
                source_id: 42,
                source_profile_type: UpstreamProfileType::Openai,
                model_kind: ModelKind::Chat,
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: UpstreamProtocol::Openai,
                selection_reason: Some("protocol_match"),
            },
            &summary,
        );
        let rendered = crate::logging::render_structured_event(
            "proxy.transform_summary",
            &transform_summary_event_fields(&fields),
        );

        assert_eq!(fields.total_fact_count, 35);
        assert_eq!(fields.retained_fact_count, 32);
        assert_eq!(fields.dropped_diagnostic_count, 3);
        assert_eq!(fields.source_profile_type, "openai");
        assert_eq!(fields.model_kind, "chat");
        assert_eq!(fields.safe_summary_count, 1);
        assert_eq!(
            fields.safe_summary_sha256.as_deref().map(str::len),
            Some(64)
        );
        assert!(fields.outcome_counts.contains("passthrough:34"));
        assert!(fields.outcome_counts.contains("observation_degraded:1"));
        assert!(rendered.contains("source_profile_type=openai"));
        assert!(rendered.contains("model_kind=chat"));
        for forbidden in ["must-not-appear", "tool_arguments", "private"] {
            assert!(!rendered.contains(forbidden));
        }
    }
}
