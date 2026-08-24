use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    cost::rating::{
        RatingContextState, RatingFingerprint, RatingIssueCode, RatingStatus, ReportedCostEvidence,
        ReportedCostProfile, ReportedCostState,
    },
    database::{
        cost_analysis::{CostAnalysisGapProjectionRow, CostAnalysisRequestProjectionRow},
        cost_fact::PersistedCostFact,
        reported_cost_evidence::PersistedReportedCostEvidence,
        request_record::RequestRecordRow,
    },
    schema::enum_def::{
        DownstreamProtocol, ModelKind, RequestRecordStatus, UpstreamProfileType, UpstreamProtocol,
    },
    usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
        UsageFinality, UsageMeter, UsageValue,
    },
};

use super::CostAnalysisGapCode;

const SOURCE_FINGERPRINT_VERSION: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RequestProjectionSource {
    pub(crate) request_record_id: i64,
    pub(crate) request_id: String,
    pub(crate) api_key_id: i64,
    pub(crate) api_key_name: String,
    pub(crate) api_key_prefix: String,
    pub(crate) api_key_last4: String,
    pub(crate) provider_id: Option<i64>,
    pub(crate) provider_name: Option<String>,
    pub(crate) model_id: Option<i64>,
    pub(crate) model_name: Option<String>,
    pub(crate) source_id: Option<i64>,
    pub(crate) source_label: Option<String>,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) upstream_protocol: Option<UpstreamProtocol>,
    pub(crate) model_kind: Option<ModelKind>,
    pub(crate) request_status: RequestRecordStatus,
    pub(crate) received_at: i64,
    pub(crate) completed_at: i64,
    pub(crate) persisted_at: i64,
    pub(crate) upstream_request_sent_after_ms: Option<i64>,
}

impl From<&RequestRecordRow> for RequestProjectionSource {
    fn from(row: &RequestRecordRow) -> Self {
        Self {
            request_record_id: row.record_id(),
            request_id: row.request_id.clone(),
            api_key_id: row.api_key_id,
            api_key_name: row.api_key_name.clone(),
            api_key_prefix: row.api_key_prefix.clone(),
            api_key_last4: row.api_key_last4.clone(),
            provider_id: row.provider_id,
            provider_name: row.provider_name.clone(),
            model_id: row.model_id,
            model_name: row.model_name.clone(),
            source_id: row.source_id,
            source_label: source_snapshot_label(row.source_profile_type, row.source_id),
            downstream_protocol: row.downstream_protocol,
            upstream_protocol: row.upstream_protocol,
            model_kind: row.model_kind,
            request_status: row.status(),
            received_at: row.received_at,
            completed_at: row.completed_at,
            persisted_at: row.persisted_at,
            upstream_request_sent_after_ms: row.upstream_request_sent_after_ms,
        }
    }
}

fn source_snapshot_label(
    profile: Option<UpstreamProfileType>,
    source_id: Option<i64>,
) -> Option<String> {
    let source_id = source_id?;
    let profile = match profile? {
        UpstreamProfileType::Openai => "OpenAI",
        UpstreamProfileType::OpenaiCompatible => "OpenAI-Compatible",
        UpstreamProfileType::Gemini => "Gemini",
        UpstreamProfileType::Vertex => "Vertex",
        UpstreamProfileType::Anthropic => "Anthropic",
        UpstreamProfileType::Responses => "Responses",
        UpstreamProfileType::GeminiOpenai => "Gemini OpenAI-Compatible",
    };
    Some(format!("{profile} · #{source_id}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LatestCostFactSource {
    Missing,
    Valid(PersistedCostFact),
    Corrupt { revision: i64 },
}

impl LatestCostFactSource {
    pub(crate) const fn revision(&self) -> i64 {
        match self {
            Self::Missing => 0,
            Self::Valid(cost_fact) => cost_fact.revision,
            Self::Corrupt { revision } => *revision,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CostAnalysisSourceSnapshot {
    pub(crate) request: RequestProjectionSource,
    pub(crate) usage: Option<UsageFact>,
    pub(crate) latest_cost_fact: LatestCostFactSource,
    pub(crate) reported: Option<PersistedReportedCostEvidence>,
}

#[derive(Clone, Debug)]
pub(crate) struct ProjectedCostAnalysisRequest {
    pub(crate) parent: CostAnalysisRequestProjectionRow,
    pub(crate) gaps: Vec<CostAnalysisGapProjectionRow>,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub(crate) enum ProjectionBuildError {
    #[error("projection epoch must be positive")]
    InvalidProjectionEpoch,
    #[error("projection timestamp is invalid")]
    InvalidProjectedAt,
    #[error("RequestRecord projection source is invalid")]
    InvalidRequestSource,
    #[error("CostFact projection source does not belong to RequestRecord")]
    CostFactReferenceMismatch,
    #[error("reported cost projection source is missing or belongs to another RequestRecord")]
    ReportedCostReferenceMismatch,
    #[error("latest CostFact revision {revision} failed integrity validation")]
    CorruptLatestCostFact { revision: i64 },
    #[error("cost event timestamp overflowed")]
    CostEventTimestampOverflow,
    #[error("CostFact context identities do not match RequestRecord snapshots")]
    CostFactContextMismatch,
    #[error("CostFact rating status and UsageFact billability disagree")]
    CostFactUsageBillabilityMismatch,
    #[error("projection gap count exceeds the persisted ordinal range")]
    GapOrdinalOverflow,
    #[error("projection source fingerprint serialization failed")]
    FingerprintSerialization,
}

#[derive(Serialize)]
struct SourceFingerprintMaterial<'a> {
    version: u8,
    request: &'a RequestProjectionSource,
    usage: &'a Option<UsageFact>,
    cost_fact: Option<&'a PersistedCostFact>,
    reported: &'a ReportedCostEvidence,
}

pub(crate) fn build_projection(
    snapshot: &CostAnalysisSourceSnapshot,
    projection_epoch: i64,
    projected_at: i64,
) -> Result<ProjectedCostAnalysisRequest, ProjectionBuildError> {
    if projection_epoch <= 0 {
        return Err(ProjectionBuildError::InvalidProjectionEpoch);
    }
    if projected_at < 0 {
        return Err(ProjectionBuildError::InvalidProjectedAt);
    }
    validate_request_source(&snapshot.request)?;

    let latest_cost_fact = match &snapshot.latest_cost_fact {
        LatestCostFactSource::Missing => None,
        LatestCostFactSource::Valid(cost_fact) => {
            if cost_fact.request_record_id != snapshot.request.request_record_id
                || cost_fact.revision <= 0
            {
                return Err(ProjectionBuildError::CostFactReferenceMismatch);
            }
            validate_cost_context(&snapshot.request, cost_fact)?;
            validate_usage_billability(snapshot.usage.as_ref(), cost_fact)?;
            Some(cost_fact)
        }
        LatestCostFactSource::Corrupt { revision } => {
            return Err(ProjectionBuildError::CorruptLatestCostFact {
                revision: *revision,
            });
        }
    };
    let synthesized_reported;
    let reported = match snapshot.reported.as_ref() {
        Some(evidence) if evidence.request_record_id == snapshot.request.request_record_id => {
            evidence
        }
        Some(_) => return Err(ProjectionBuildError::ReportedCostReferenceMismatch),
        None => {
            synthesized_reported = PersistedReportedCostEvidence {
                request_record_id: snapshot.request.request_record_id,
                evidence: ReportedCostEvidence::try_new(
                    ReportedCostProfile::None,
                    ReportedCostState::Absent,
                    None,
                    None,
                    None,
                    None,
                    None,
                    snapshot.request.completed_at,
                )
                .map_err(|_| ProjectionBuildError::ReportedCostReferenceMismatch)?,
            };
            &synthesized_reported
        }
    };

    let source_fingerprint = source_fingerprint(
        &snapshot.request,
        &snapshot.usage,
        latest_cost_fact,
        reported,
    )?;
    let source_cost_fact_revision = latest_cost_fact.map_or(0, |cost_fact| cost_fact.revision);
    let source_changed_at = latest_cost_fact
        .map_or(snapshot.request.persisted_at, |cost_fact| {
            snapshot.request.persisted_at.max(cost_fact.created_at)
        })
        .max(reported.evidence.observed_at());
    let upstream_dispatched = snapshot.request.upstream_request_sent_after_ms.is_some();
    let cost_event_at = latest_cost_fact
        .and_then(|cost_fact| cost_fact.fact.context())
        .map(|context| context.pricing_at())
        .map(Ok)
        .unwrap_or_else(|| {
            snapshot.request.upstream_request_sent_after_ms.map_or(
                Ok(snapshot.request.received_at),
                |after_ms| {
                    snapshot
                        .request
                        .received_at
                        .checked_add(after_ms)
                        .ok_or(ProjectionBuildError::CostEventTimestampOverflow)
                },
            )
        })?;

    let usage = snapshot.usage.as_ref();
    let token_uncached_input = usage_pair(usage, UsageField::Meter(UsageMeter::TokenUncachedInput));
    let token_cache_write = usage_pair(usage, UsageField::Meter(UsageMeter::TokenCacheWrite));
    let token_cache_read = usage_pair(usage, UsageField::Meter(UsageMeter::TokenCacheRead));
    let token_output = usage_pair(usage, UsageField::Meter(UsageMeter::TokenOutput));
    let request_count = usage_pair(usage, UsageField::Meter(UsageMeter::RequestCount));
    let image_input_count = usage_pair(usage, UsageField::Meter(UsageMeter::ImageInputCount));
    let image_output_count = usage_pair(usage, UsageField::Meter(UsageMeter::ImageOutputCount));
    let reasoning_output_tokens = usage_pair(
        usage,
        UsageField::Detail(UsageDetail::ReasoningOutputTokens),
    );
    let image_input_tokens = usage_pair(usage, UsageField::Detail(UsageDetail::ImageInputTokens));
    let image_output_tokens = usage_pair(usage, UsageField::Detail(UsageDetail::ImageOutputTokens));

    let fact = latest_cost_fact.map(|cost_fact| &cost_fact.fact);
    let context = fact.and_then(|fact| fact.context());
    let version = context.and_then(|context| context.version());
    let calculated = fact.and_then(|fact| fact.calculated());
    let known_subtotal = fact.and_then(|fact| fact.known_subtotal());
    let version_currency_code = version.map(|version| version.currency().as_str().to_string());
    let calculated_currency_code = calculated.map(|money| money.currency.as_str().to_string());
    let known_subtotal_currency_code =
        known_subtotal.map(|money| money.currency.as_str().to_string());
    let local_currency_code = calculated_currency_code
        .as_ref()
        .or(known_subtotal_currency_code.as_ref())
        .or(version_currency_code.as_ref())
        .cloned();
    let reported_currency_code = match reported.evidence.profile() {
        ReportedCostProfile::None => None,
        ReportedCostProfile::OpenrouterUsageCostUsd => Some("USD".to_string()),
    };

    let parent = CostAnalysisRequestProjectionRow {
        request_record_id: snapshot.request.request_record_id,
        projection_epoch,
        source_fingerprint,
        source_cost_fact_revision,
        source_changed_at,
        projected_at,
        request_id: snapshot.request.request_id.clone(),
        api_key_id: snapshot.request.api_key_id,
        api_key_name: snapshot.request.api_key_name.clone(),
        api_key_prefix: snapshot.request.api_key_prefix.clone(),
        api_key_last4: snapshot.request.api_key_last4.clone(),
        provider_id: snapshot.request.provider_id,
        provider_name: snapshot.request.provider_name.clone(),
        model_id: snapshot.request.model_id,
        model_name: snapshot.request.model_name.clone(),
        source_id: snapshot.request.source_id,
        source_label: snapshot.request.source_label.clone(),
        downstream_protocol: downstream_protocol_name(snapshot.request.downstream_protocol).into(),
        upstream_protocol: snapshot
            .request
            .upstream_protocol
            .map(upstream_protocol_name)
            .map(str::to_string),
        model_kind: snapshot
            .request
            .model_kind
            .map(model_kind_name)
            .map(str::to_string),
        request_status: snapshot.request.request_status.as_str().into(),
        upstream_dispatched,
        received_at: snapshot.request.received_at,
        completed_at: snapshot.request.completed_at,
        cost_event_at,
        usage_billability: usage.map(|fact| encode_billability(fact.billability())),
        usage_completeness: usage.map(|fact| encode_completeness(fact.completeness())),
        usage_finality: usage.map(|fact| encode_finality(fact.finality())),
        token_uncached_input_quantity: token_uncached_input.0,
        token_uncached_input_source: token_uncached_input.1,
        token_cache_write_quantity: token_cache_write.0,
        token_cache_write_source: token_cache_write.1,
        token_cache_read_quantity: token_cache_read.0,
        token_cache_read_source: token_cache_read.1,
        token_output_quantity: token_output.0,
        token_output_source: token_output.1,
        request_count_quantity: request_count.0,
        request_count_source: request_count.1,
        image_input_count_quantity: image_input_count.0,
        image_input_count_source: image_input_count.1,
        image_output_count_quantity: image_output_count.0,
        image_output_count_source: image_output_count.1,
        reasoning_output_tokens_quantity: reasoning_output_tokens.0,
        reasoning_output_tokens_source: reasoning_output_tokens.1,
        image_input_tokens_quantity: image_input_tokens.0,
        image_input_tokens_source: image_input_tokens.1,
        image_output_tokens_quantity: image_output_tokens.0,
        image_output_tokens_source: image_output_tokens.1,
        rating_status: fact.map(|fact| rating_status_name(fact.status()).into()),
        context_state: context.map(|context| context_state_name(context.state()).into()),
        rate_card_id: context
            .and_then(|context| context.binding())
            .map(|binding| binding.rate_card_id()),
        rate_card_version_id: version.map(|version| version.version_id()),
        rate_card_version_number: version.map(|version| version.version_number()),
        promotion_id: context
            .and_then(|context| context.promotion())
            .map(|promotion| promotion.id()),
        version_currency_code,
        calculated_currency_code,
        calculated_amount_picos: calculated.map(|money| money.amount_picos),
        known_subtotal_currency_code,
        known_subtotal_amount_picos: known_subtotal.map(|money| money.amount_picos),
        local_currency_code,
        reported_profile: reported_profile_name(reported.evidence.profile()).into(),
        reported_state: reported_state_name(reported.evidence.state()).into(),
        reported_currency_code,
        reported_amount_picos: reported
            .evidence
            .amount()
            .map(|amount| amount.amount_picos()),
    };
    let gaps = build_gaps(
        snapshot,
        latest_cost_fact,
        &parent,
        reported.evidence.profile(),
        reported.evidence.state(),
    )?;

    Ok(ProjectedCostAnalysisRequest { parent, gaps })
}

fn validate_request_source(request: &RequestProjectionSource) -> Result<(), ProjectionBuildError> {
    let valid_request_id = request.request_id.len() == 36
        && request.request_id == request.request_id.to_ascii_lowercase()
        && request
            .request_id
            .bytes()
            .enumerate()
            .all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            });
    if request.request_record_id <= 0
        || request.api_key_id <= 0
        || request.provider_id.is_some_and(|id| id <= 0)
        || request.model_id.is_some_and(|id| id <= 0)
        || request.source_id.is_some_and(|id| id <= 0)
        || request.received_at < 0
        || request.completed_at < request.received_at
        || request.persisted_at < request.completed_at
        || request
            .upstream_request_sent_after_ms
            .is_some_and(|after_ms| after_ms < 0)
        || !valid_request_id
    {
        return Err(ProjectionBuildError::InvalidRequestSource);
    }
    Ok(())
}

fn validate_cost_context(
    request: &RequestProjectionSource,
    cost_fact: &PersistedCostFact,
) -> Result<(), ProjectionBuildError> {
    if let Some(context) = cost_fact.fact.context()
        && (request.provider_id != Some(context.provider_id())
            || request.model_id != Some(context.model_id())
            || request.source_id != Some(context.upstream_source_id()))
    {
        return Err(ProjectionBuildError::CostFactContextMismatch);
    }
    Ok(())
}

fn validate_usage_billability(
    usage: Option<&UsageFact>,
    cost_fact: &PersistedCostFact,
) -> Result<(), ProjectionBuildError> {
    let Some(usage) = usage else {
        return Ok(());
    };
    let statuses_agree = matches!(usage.billability(), UsageBillability::NotBillable)
        == matches!(cost_fact.fact.status(), RatingStatus::NotBillable);
    if !statuses_agree {
        return Err(ProjectionBuildError::CostFactUsageBillabilityMismatch);
    }
    Ok(())
}

fn source_fingerprint(
    request: &RequestProjectionSource,
    usage: &Option<UsageFact>,
    cost_fact: Option<&PersistedCostFact>,
    reported: &PersistedReportedCostEvidence,
) -> Result<String, ProjectionBuildError> {
    let encoded = serde_json::to_vec(&SourceFingerprintMaterial {
        version: SOURCE_FINGERPRINT_VERSION,
        request,
        usage,
        cost_fact,
        reported: &reported.evidence,
    })
    .map_err(|_| ProjectionBuildError::FingerprintSerialization)?;
    Ok(RatingFingerprint::from_bytes(Sha256::digest(encoded).into()).as_hex())
}

fn build_gaps(
    snapshot: &CostAnalysisSourceSnapshot,
    cost_fact: Option<&PersistedCostFact>,
    parent: &CostAnalysisRequestProjectionRow,
    reported_profile: ReportedCostProfile,
    reported_state: ReportedCostState,
) -> Result<Vec<CostAnalysisGapProjectionRow>, ProjectionBuildError> {
    let mut values = Vec::new();
    if parent.upstream_dispatched && cost_fact.is_none() {
        values.push((
            CostAnalysisGapCode::RatingEvidenceMissing,
            None,
            None,
            Some("dispatched request has no CostFact evidence".to_string()),
        ));
    }
    if parent.upstream_dispatched && snapshot.usage.is_none() {
        values.push((
            CostAnalysisGapCode::UsageEvidenceMissing,
            None,
            None,
            Some("dispatched request has no UsageFact evidence".to_string()),
        ));
    }
    if let Some(cost_fact) = cost_fact {
        values.extend(cost_fact.fact.issues().iter().map(|issue| {
            (
                map_rating_issue_code(issue.code),
                issue.meter,
                issue.rule_id,
                issue.safe_message.clone(),
            )
        }));
    }
    match (reported_profile, reported_state) {
        (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Absent) => values.push((
            CostAnalysisGapCode::ReportedCostMissing,
            None,
            None,
            Some("configured producer returned no reported cost".to_string()),
        )),
        (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Invalid) => values.push((
            CostAnalysisGapCode::ReportedCostInvalid,
            None,
            None,
            Some("configured producer returned invalid reported cost".to_string()),
        )),
        _ => {}
    }
    if reported_profile == ReportedCostProfile::OpenrouterUsageCostUsd
        && reported_state == ReportedCostState::Reported
        && parent.rating_status.as_deref() == Some("RATED")
        && parent
            .local_currency_code
            .as_deref()
            .is_some_and(|currency| currency != "USD")
    {
        values.push((
            CostAnalysisGapCode::ReportedCurrencyMismatch,
            None,
            None,
            Some("local and reported cost currencies differ".to_string()),
        ));
    }

    values
        .into_iter()
        .enumerate()
        .map(|(ordinal, (code, meter, rule_id, safe_message))| {
            Ok(CostAnalysisGapProjectionRow {
                request_record_id: parent.request_record_id,
                ordinal: i16::try_from(ordinal)
                    .map_err(|_| ProjectionBuildError::GapOrdinalOverflow)?,
                projection_epoch: parent.projection_epoch,
                source_cost_fact_revision: parent.source_cost_fact_revision,
                code: gap_code_name(code).into(),
                meter: meter.map(|meter| meter.as_str().to_string()),
                rule_id,
                safe_message,
            })
        })
        .collect()
}

#[derive(Clone, Copy)]
enum UsageField {
    Meter(UsageMeter),
    Detail(UsageDetail),
}

fn usage_pair(usage: Option<&UsageFact>, field: UsageField) -> (Option<i64>, Option<i16>) {
    let Some(usage) = usage else {
        return (None, None);
    };
    let value = match field {
        UsageField::Meter(meter) => usage.meters().get(meter),
        UsageField::Detail(detail) => usage.details().get(detail),
    };
    match value {
        UsageValue::NotApplicable => (None, None),
        UsageValue::Unavailable => (None, Some(0)),
        UsageValue::Known { quantity, source } => (
            Some(quantity.get()),
            Some(match source {
                UsageEvidenceSource::Unavailable => unreachable!("known usage source"),
                UsageEvidenceSource::ProviderReported => 1,
                UsageEvidenceSource::DerivedExact => 2,
            }),
        ),
    }
}

const fn encode_billability(value: UsageBillability) -> i16 {
    match value {
        UsageBillability::NotBillable => 0,
        UsageBillability::Billable => 1,
    }
}

const fn encode_completeness(value: UsageCompleteness) -> i16 {
    match value {
        UsageCompleteness::Partial => 0,
        UsageCompleteness::Complete => 1,
    }
}

const fn encode_finality(value: UsageFinality) -> i16 {
    match value {
        UsageFinality::NonFinal => 0,
        UsageFinality::Final => 1,
    }
}

const fn downstream_protocol_name(value: DownstreamProtocol) -> &'static str {
    match value {
        DownstreamProtocol::Openai => "OPENAI",
        DownstreamProtocol::Responses => "RESPONSES",
        DownstreamProtocol::Anthropic => "ANTHROPIC",
        DownstreamProtocol::Gemini => "GEMINI",
    }
}

const fn upstream_protocol_name(value: UpstreamProtocol) -> &'static str {
    match value {
        UpstreamProtocol::Openai => "OPENAI",
        UpstreamProtocol::Responses => "RESPONSES",
        UpstreamProtocol::Anthropic => "ANTHROPIC",
        UpstreamProtocol::Gemini => "GEMINI",
    }
}

const fn model_kind_name(value: ModelKind) -> &'static str {
    match value {
        ModelKind::Chat => "CHAT",
        ModelKind::Embedding => "EMBEDDING",
        ModelKind::Rerank => "RERANK",
    }
}

const fn rating_status_name(value: RatingStatus) -> &'static str {
    match value {
        RatingStatus::Rated => "RATED",
        RatingStatus::PartiallyRated => "PARTIALLY_RATED",
        RatingStatus::Unrated => "UNRATED",
        RatingStatus::RatingFailed => "RATING_FAILED",
        RatingStatus::NotBillable => "NOT_BILLABLE",
    }
}

const fn context_state_name(value: RatingContextState) -> &'static str {
    match value {
        RatingContextState::Resolved => "RESOLVED",
        RatingContextState::MissingBinding => "MISSING_BINDING",
        RatingContextState::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        RatingContextState::ResolutionFailed => "RESOLUTION_FAILED",
    }
}

const fn reported_profile_name(value: ReportedCostProfile) -> &'static str {
    match value {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

const fn reported_state_name(value: ReportedCostState) -> &'static str {
    match value {
        ReportedCostState::Absent => "ABSENT",
        ReportedCostState::Reported => "REPORTED",
        ReportedCostState::Invalid => "INVALID",
    }
}

const fn map_rating_issue_code(value: RatingIssueCode) -> CostAnalysisGapCode {
    match value {
        RatingIssueCode::MissingBinding => CostAnalysisGapCode::MissingBinding,
        RatingIssueCode::MissingEffectiveVersion => CostAnalysisGapCode::MissingEffectiveVersion,
        RatingIssueCode::MissingUsage => CostAnalysisGapCode::MissingUsage,
        RatingIssueCode::MissingPrice => CostAnalysisGapCode::MissingPrice,
        RatingIssueCode::TierBasisUnavailable => CostAnalysisGapCode::TierBasisUnavailable,
        RatingIssueCode::Overflow => CostAnalysisGapCode::Overflow,
        RatingIssueCode::ContextResolutionFailed => CostAnalysisGapCode::ContextResolutionFailed,
        RatingIssueCode::InternalRatingFailure => CostAnalysisGapCode::InternalRatingFailure,
    }
}

const fn gap_code_name(value: CostAnalysisGapCode) -> &'static str {
    match value {
        CostAnalysisGapCode::RatingEvidenceMissing => "RATING_EVIDENCE_MISSING",
        CostAnalysisGapCode::UsageEvidenceMissing => "USAGE_EVIDENCE_MISSING",
        CostAnalysisGapCode::MissingBinding => "MISSING_BINDING",
        CostAnalysisGapCode::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        CostAnalysisGapCode::MissingUsage => "MISSING_USAGE",
        CostAnalysisGapCode::MissingPrice => "MISSING_PRICE",
        CostAnalysisGapCode::TierBasisUnavailable => "TIER_BASIS_UNAVAILABLE",
        CostAnalysisGapCode::Overflow => "OVERFLOW",
        CostAnalysisGapCode::ContextResolutionFailed => "CONTEXT_RESOLUTION_FAILED",
        CostAnalysisGapCode::InternalRatingFailure => "INTERNAL_RATING_FAILURE",
        CostAnalysisGapCode::ReportedCostMissing => "REPORTED_COST_MISSING",
        CostAnalysisGapCode::ReportedCostInvalid => "REPORTED_COST_INVALID",
        CostAnalysisGapCode::ReportedCurrencyMismatch => "REPORTED_CURRENCY_MISMATCH",
        CostAnalysisGapCode::ProjectionIntegrity => "PROJECTION_INTEGRITY",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            rate_card::{
                ChargeTrigger, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
                RateCardConfigCandidate,
            },
            rating::{
                CostFactDraft, CostFactIssue, MoneyPicos, OPENROUTER_REPORTED_COST_JSON_PATH,
                RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
                RatingTrigger, ReportedCostEvidence, ReportedUsdAmount,
            },
        },
        usage::{UsageObservation, UsageProducerProfile},
    };

    const REQUEST_ID: &str = "75a50000-0000-4000-8000-000000000075";

    fn gap_test_shape(
        gap: &CostAnalysisGapProjectionRow,
    ) -> (
        i64,
        i16,
        i64,
        i64,
        &str,
        Option<&str>,
        Option<i64>,
        Option<&str>,
    ) {
        (
            gap.request_record_id,
            gap.ordinal,
            gap.projection_epoch,
            gap.source_cost_fact_revision,
            gap.code.as_str(),
            gap.meter.as_deref(),
            gap.rule_id,
            gap.safe_message.as_deref(),
        )
    }

    fn request(dispatched: bool) -> RequestProjectionSource {
        RequestProjectionSource {
            request_record_id: 75,
            request_id: REQUEST_ID.into(),
            api_key_id: 14,
            api_key_name: "snapshot key".into(),
            api_key_prefix: "cyde".into(),
            api_key_last4: "last".into(),
            provider_id: dispatched.then_some(10),
            provider_name: dispatched.then(|| "snapshot provider".into()),
            model_id: dispatched.then_some(20),
            model_name: dispatched.then(|| "snapshot model".into()),
            source_id: dispatched.then_some(30),
            source_label: dispatched.then(|| "OpenAI-Compatible · #30".into()),
            downstream_protocol: DownstreamProtocol::Openai,
            upstream_protocol: dispatched.then_some(UpstreamProtocol::Openai),
            model_kind: dispatched.then_some(ModelKind::Chat),
            request_status: RequestRecordStatus::Success,
            received_at: 100,
            completed_at: 110,
            persisted_at: 111,
            upstream_request_sent_after_ms: dispatched.then_some(5),
        }
    }

    fn usage(profile: UsageProducerProfile, complete: bool, finality: UsageFinality) -> UsageFact {
        let mut observation = UsageObservation::dispatched(profile);
        if complete {
            for meter in UsageMeter::ALL {
                if meter != UsageMeter::RequestCount && profile.is_meter_applicable(meter) {
                    observation
                        .observe_meter(meter, 7, UsageEvidenceSource::ProviderReported)
                        .unwrap();
                }
            }
            for detail in UsageDetail::ALL {
                if profile.is_detail_applicable(detail) {
                    observation
                        .observe_detail(detail, 3, UsageEvidenceSource::ProviderReported)
                        .unwrap();
                }
            }
        }
        UsageFact::freeze(observation, finality).unwrap().fact
    }

    fn context(currency: &str, state: RatingContextState) -> RatingContextSnapshot {
        let binding = RateCardBindingSnapshot::try_new(20, 4, 40).unwrap();
        let version = RateCardVersionSnapshot::try_new(
            40,
            41,
            2,
            3,
            ModelKind::Chat,
            CurrencyCode::parse(currency).unwrap(),
            90,
            RateCardConfigCandidate {
                effective_from: Some(90),
                base: Some(PriceBandCandidate {
                    min_total_input_tokens: 0,
                    items: vec![PriceItemCandidate {
                        meter: UsageMeter::RequestCount,
                        amount_picos: 5,
                        pricing_quantity: 1,
                        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                    }],
                }),
                tiers: Vec::new(),
                tou_windows: Vec::new(),
            },
        )
        .unwrap();
        let (binding, version) = match state {
            RatingContextState::Resolved => (Some(binding), Some(version)),
            RatingContextState::MissingBinding => (None, None),
            RatingContextState::MissingEffectiveVersion | RatingContextState::ResolutionFailed => {
                (Some(binding), None)
            }
        };
        RatingContextSnapshot::try_new(105, 10, 20, 30, binding, version, None, state).unwrap()
    }

    fn issue(ordinal: i16, code: RatingIssueCode) -> CostFactIssue {
        CostFactIssue::try_new(
            ordinal,
            code,
            Some(UsageMeter::TokenOutput),
            Some(i64::from(ordinal) + 1),
            Some(format!("safe issue {ordinal}")),
        )
        .unwrap()
    }

    fn draft(
        status: RatingStatus,
        currency: &str,
        trigger: RatingTrigger,
        issues: Vec<CostFactIssue>,
    ) -> CostFactDraft {
        let resolved = context(currency, RatingContextState::Resolved);
        let missing = context(currency, RatingContextState::MissingBinding);
        let failed = context(currency, RatingContextState::ResolutionFailed);
        let money = || MoneyPicos::try_new(CurrencyCode::parse(currency).unwrap(), 0).unwrap();
        let (context, calculated, known_subtotal) = match status {
            RatingStatus::Rated => (Some(resolved), Some(money()), None),
            RatingStatus::PartiallyRated => (Some(resolved), None, Some(money())),
            RatingStatus::Unrated => (Some(missing), None, None),
            RatingStatus::RatingFailed => (Some(failed), None, Some(money())),
            RatingStatus::NotBillable => (None, None, None),
        };
        CostFactDraft::try_new(
            trigger,
            (trigger == RatingTrigger::ManualRerate).then(|| "operator rerate".into()),
            status,
            context,
            calculated,
            known_subtotal,
            Vec::new(),
            issues,
            RatingFingerprint::from_bytes([status as u8 + 1; 32]),
        )
        .unwrap()
    }

    fn persisted_fact(
        status: RatingStatus,
        currency: &str,
        revision: i64,
        trigger: RatingTrigger,
        issues: Vec<CostFactIssue>,
    ) -> PersistedCostFact {
        PersistedCostFact {
            id: 100 + revision,
            request_record_id: 75,
            revision,
            created_at: 120 + revision,
            fact: draft(status, currency, trigger, issues),
        }
    }

    fn reported(
        profile: ReportedCostProfile,
        state: ReportedCostState,
        observed_at: i64,
    ) -> PersistedReportedCostEvidence {
        let amount = (state == ReportedCostState::Reported)
            .then(|| ReportedUsdAmount::from_picos(7).unwrap());
        let evidence = ReportedCostEvidence::try_new(
            profile,
            state,
            amount,
            amount.map(|amount| amount.as_decimal_string()),
            (profile == ReportedCostProfile::OpenrouterUsageCostUsd)
                .then(|| OPENROUTER_REPORTED_COST_JSON_PATH.into()),
            None,
            (state == ReportedCostState::Invalid).then(|| "INVALID_REPORTED_COST".into()),
            observed_at,
        )
        .unwrap();
        PersistedReportedCostEvidence {
            request_record_id: 75,
            evidence,
        }
    }

    fn snapshot(dispatched: bool) -> CostAnalysisSourceSnapshot {
        CostAnalysisSourceSnapshot {
            request: request(dispatched),
            usage: None,
            latest_cost_fact: LatestCostFactSource::Missing,
            reported: Some(reported(
                ReportedCostProfile::None,
                ReportedCostState::Absent,
                112,
            )),
        }
    }

    #[test]
    fn dispatched_missing_facts_are_unknown_with_stable_synthetic_gaps_and_fingerprint() {
        let source = snapshot(true);
        let first = build_projection(&source, 1, 130).unwrap();
        let replay = build_projection(&source, 1, 999).unwrap();

        assert_eq!(first.parent.source_cost_fact_revision, 0);
        assert_eq!(first.parent.cost_event_at, 105);
        assert!(first.parent.rating_status.is_none());
        assert!(first.parent.usage_billability.is_none());
        assert!(first.parent.request_count_quantity.is_none());
        assert_eq!(
            first.parent.source_fingerprint,
            replay.parent.source_fingerprint
        );
        assert_eq!(first.parent.source_fingerprint.len(), 64);
        assert_eq!(
            first
                .gaps
                .iter()
                .map(|gap| gap.code.as_str())
                .collect::<Vec<_>>(),
            vec!["RATING_EVIDENCE_MISSING", "USAGE_EVIDENCE_MISSING"]
        );
        assert_eq!(
            first.gaps.iter().map(gap_test_shape).collect::<Vec<_>>(),
            replay.gaps.iter().map(gap_test_shape).collect::<Vec<_>>()
        );
    }

    #[test]
    fn non_dispatched_request_has_no_synthetic_rating_or_usage_gap() {
        let projection = build_projection(&snapshot(false), 1, 120).unwrap();
        assert!(!projection.parent.upstream_dispatched);
        assert_eq!(projection.parent.cost_event_at, 100);
        assert!(projection.gaps.is_empty());
    }

    #[test]
    fn absent_reported_row_synthesizes_the_none_profile_for_delayed_and_pre_send_facts() {
        for dispatched in [false, true] {
            let mut source = snapshot(dispatched);
            source.reported = None;
            let projection = build_projection(&source, 1, 120).unwrap();
            assert_eq!(projection.parent.reported_profile, "NONE");
            assert_eq!(projection.parent.reported_state, "ABSENT");
            assert_eq!(projection.parent.reported_currency_code, None);
            assert_eq!(projection.parent.reported_amount_picos, None);
            assert!(projection.gaps.iter().all(|gap| !matches!(
                gap.code.as_str(),
                "REPORTED_COST_MISSING" | "REPORTED_COST_INVALID"
            )));
        }

        let mut wrong_reference = snapshot(true);
        wrong_reference.reported.as_mut().unwrap().request_record_id += 1;
        assert!(matches!(
            build_projection(&wrong_reference, 1, 120),
            Err(ProjectionBuildError::ReportedCostReferenceMismatch)
        ));
    }

    #[test]
    fn five_rating_statuses_preserve_zero_null_and_known_contribution_shapes() {
        for status in RatingStatus::ALL {
            let mut source = snapshot(true);
            source.usage = Some(usage(
                if status == RatingStatus::NotBillable {
                    UsageProducerProfile::GeminiCountTokens
                } else {
                    UsageProducerProfile::OpenAiGeneration
                },
                false,
                UsageFinality::Final,
            ));
            source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
                status,
                "USD",
                1,
                RatingTrigger::Initial,
                if matches!(status, RatingStatus::Rated | RatingStatus::NotBillable) {
                    Vec::new()
                } else {
                    vec![issue(0, RatingIssueCode::MissingPrice)]
                },
            ));
            let projection = build_projection(&source, 1, 130).unwrap();
            assert_eq!(
                projection.parent.rating_status.as_deref(),
                Some(rating_status_name(status))
            );
            assert_eq!(
                projection.parent.usage_billability,
                Some(i16::from(status != RatingStatus::NotBillable))
            );
            match status {
                RatingStatus::Rated => {
                    assert_eq!(projection.parent.calculated_amount_picos, Some(0));
                    assert_eq!(projection.parent.known_subtotal_amount_picos, None);
                }
                RatingStatus::PartiallyRated | RatingStatus::RatingFailed => {
                    assert_eq!(projection.parent.calculated_amount_picos, None);
                    assert_eq!(projection.parent.known_subtotal_amount_picos, Some(0));
                    assert_eq!(
                        projection.parent.local_currency_code.as_deref(),
                        Some("USD")
                    );
                }
                RatingStatus::Unrated | RatingStatus::NotBillable => {
                    assert_eq!(projection.parent.calculated_amount_picos, None);
                    assert_eq!(projection.parent.known_subtotal_amount_picos, None);
                }
            }
        }
    }

    #[test]
    fn usage_orthogonal_state_and_all_seven_plus_three_values_are_snapshotted() {
        let mut source = snapshot(true);
        source.usage = Some(usage(
            UsageProducerProfile::GeminiGeneration,
            true,
            UsageFinality::NonFinal,
        ));
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        let projection = build_projection(&source, 1, 130).unwrap();
        assert_eq!(projection.parent.usage_billability, Some(1));
        assert_eq!(projection.parent.usage_completeness, Some(1));
        assert_eq!(projection.parent.usage_finality, Some(0));
        assert_eq!(projection.parent.token_uncached_input_quantity, Some(7));
        assert_eq!(projection.parent.request_count_quantity, Some(1));
        assert_eq!(projection.parent.request_count_source, Some(2));
        assert_eq!(projection.parent.image_output_count_quantity, Some(7));
        assert_eq!(projection.parent.reasoning_output_tokens_quantity, Some(3));
        assert_eq!(projection.parent.image_input_tokens_quantity, Some(3));
        assert_eq!(projection.parent.image_output_tokens_quantity, Some(3));

        let not_billable = usage(
            UsageProducerProfile::GeminiCountTokens,
            false,
            UsageFinality::Final,
        );
        assert_eq!(not_billable.billability(), UsageBillability::NotBillable);
    }

    #[test]
    fn reported_three_state_and_currency_mismatch_gaps_are_closed() {
        for (state, expected_gap) in [
            (ReportedCostState::Absent, Some("REPORTED_COST_MISSING")),
            (ReportedCostState::Invalid, Some("REPORTED_COST_INVALID")),
            (ReportedCostState::Reported, None),
        ] {
            let mut source = snapshot(true);
            source.usage = Some(usage(
                UsageProducerProfile::OpenAiGeneration,
                false,
                UsageFinality::Final,
            ));
            source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
                RatingStatus::Rated,
                "USD",
                1,
                RatingTrigger::Initial,
                Vec::new(),
            ));
            source.reported = Some(reported(
                ReportedCostProfile::OpenrouterUsageCostUsd,
                state,
                125,
            ));
            let projection = build_projection(&source, 1, 130).unwrap();
            assert_eq!(
                projection.parent.reported_currency_code.as_deref(),
                Some("USD")
            );
            assert_eq!(
                projection.gaps.iter().find_map(|gap| {
                    gap.code
                        .starts_with("REPORTED_COST")
                        .then_some(gap.code.as_str())
                }),
                expected_gap
            );
        }

        let mut mismatch = snapshot(true);
        mismatch.usage = Some(usage(
            UsageProducerProfile::OpenAiGeneration,
            false,
            UsageFinality::Final,
        ));
        mismatch.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "EUR",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        mismatch.reported = Some(reported(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            125,
        ));
        let projection = build_projection(&mismatch, 1, 130).unwrap();
        assert!(
            projection
                .gaps
                .iter()
                .any(|gap| gap.code == "REPORTED_CURRENCY_MISMATCH")
        );
    }

    #[test]
    fn all_rating_issue_codes_map_to_ordered_safe_projection_gaps() {
        let codes = [
            RatingIssueCode::MissingBinding,
            RatingIssueCode::MissingEffectiveVersion,
            RatingIssueCode::MissingUsage,
            RatingIssueCode::MissingPrice,
            RatingIssueCode::TierBasisUnavailable,
            RatingIssueCode::Overflow,
            RatingIssueCode::ContextResolutionFailed,
            RatingIssueCode::InternalRatingFailure,
        ];
        let mut source = snapshot(true);
        source.usage = Some(usage(
            UsageProducerProfile::OpenAiGeneration,
            false,
            UsageFinality::Final,
        ));
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::RatingFailed,
            "USD",
            1,
            RatingTrigger::Initial,
            codes
                .into_iter()
                .enumerate()
                .map(|(ordinal, code)| issue(i16::try_from(ordinal).unwrap(), code))
                .collect(),
        ));
        let projection = build_projection(&source, 7, 130).unwrap();
        assert_eq!(projection.gaps.len(), 8);
        for (ordinal, gap) in projection.gaps.iter().enumerate() {
            let expected_message = format!("safe issue {ordinal}");
            assert_eq!(gap.ordinal, i16::try_from(ordinal).unwrap());
            assert_eq!(gap.projection_epoch, 7);
            assert_eq!(gap.source_cost_fact_revision, 1);
            assert_eq!(gap.safe_message.as_deref(), Some(expected_message.as_str()));
        }
    }

    #[test]
    fn rerate_revision_changes_fingerprint_but_keeps_original_cost_event_bucket() {
        let mut source = snapshot(true);
        source.usage = Some(usage(
            UsageProducerProfile::OpenAiGeneration,
            false,
            UsageFinality::Final,
        ));
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        let initial = build_projection(&source, 1, 130).unwrap();
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            100,
            RatingTrigger::ManualRerate,
            Vec::new(),
        ));
        let rerated = build_projection(&source, 1, 230).unwrap();
        assert_eq!(initial.parent.cost_event_at, 105);
        assert_eq!(rerated.parent.cost_event_at, 105);
        assert_eq!(rerated.parent.source_cost_fact_revision, 100);
        assert_ne!(
            initial.parent.source_fingerprint,
            rerated.parent.source_fingerprint
        );
    }

    #[test]
    fn corrupt_highest_revision_and_snapshot_reference_mismatches_fail_closed() {
        let mut source = snapshot(true);
        source.latest_cost_fact = LatestCostFactSource::Corrupt { revision: 2 };
        assert_eq!(
            build_projection(&source, 1, 130).unwrap_err(),
            ProjectionBuildError::CorruptLatestCostFact { revision: 2 }
        );

        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        source.request.provider_id = Some(999);
        assert_eq!(
            build_projection(&source, 1, 130).unwrap_err(),
            ProjectionBuildError::CostFactContextMismatch
        );
    }

    #[test]
    fn usage_and_cost_fact_billability_mismatch_fails_closed() {
        let mut source = snapshot(true);
        source.usage = Some(usage(
            UsageProducerProfile::GeminiCountTokens,
            false,
            UsageFinality::Final,
        ));
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        assert_eq!(
            build_projection(&source, 1, 130).unwrap_err(),
            ProjectionBuildError::CostFactUsageBillabilityMismatch
        );
    }

    #[test]
    fn source_changed_at_is_maximum_of_request_cost_and_reported_facts() {
        let mut source = snapshot(true);
        source.latest_cost_fact = LatestCostFactSource::Valid(persisted_fact(
            RatingStatus::Rated,
            "USD",
            1,
            RatingTrigger::Initial,
            Vec::new(),
        ));
        source.reported = Some(reported(
            ReportedCostProfile::None,
            ReportedCostState::Absent,
            999,
        ));
        assert_eq!(
            build_projection(&source, 1, 1_000)
                .unwrap()
                .parent
                .source_changed_at,
            999
        );
    }
}
