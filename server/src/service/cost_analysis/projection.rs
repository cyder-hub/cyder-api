use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use {
    cyder_database::{
        cost_analysis::{
            CostAnalysisMeasureProjectionRow, CostAnalysisRequestProjectionRow,
            CostAnalysisSourceSnapshot, LatestCostFactSource, LatestUsdCostFactSource,
            ProjectedCostAnalysisRequest, RequestProjectionSource,
        },
        cost_fact::PersistedCostFact,
        cost_usd::PersistedUsdCostFact,
        reported_cost_evidence::PersistedReportedCostEvidence,
    },
    cyder_domain::{
        cost::{
            UsdCaptureSource, UsdCostCoverage,
            analysis::{
                COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1, CostAnalysisGapCodeV1,
                CostAnalysisGapV1, CostAnalysisLocalContextV1, CostAnalysisMeasureDetailError,
                CostAnalysisMeasureDetailV1, CostAnalysisPricingRuleRefV1,
                encode_cost_analysis_measure_detail,
            },
            rating::{
                RatingIssueCode, RatingStatus, ReportedCostEvidence, ReportedCostProfile,
                ReportedCostState,
            },
        },
        enums::{DownstreamProtocol, ModelKind, UpstreamProtocol},
        usage::{
            UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFact,
            UsageFinality, UsageMeter, UsageValue,
        },
    },
};

const SOURCE_FINGERPRINT_VERSION: u8 = 4;
const USAGE_SOURCE_MASK: i16 = 1;
const COST_SOURCE_MASK: i16 = 2;
const REPORTED_SOURCE_MASK: i16 = 4;

#[derive(Debug, Error)]
pub(crate) enum ProjectionBuildError {
    #[error("projection epoch must be positive")]
    InvalidProjectionEpoch,
    #[error("projection timestamp is invalid")]
    InvalidProjectedAt,
    #[error("RequestRecord projection source is invalid")]
    InvalidRequestSource,
    #[error("CostFact projection source does not belong to RequestRecord")]
    CostFactReferenceMismatch,
    #[error("USD CostFact projection source does not belong to RequestRecord")]
    UsdCostFactReferenceMismatch,
    #[error("reported cost projection source belongs to another RequestRecord")]
    ReportedCostReferenceMismatch,
    #[error("CostFact failed integrity validation")]
    CorruptCostFact,
    #[error("USD CostFact failed integrity validation")]
    CorruptUsdCostFact,
    #[error("CostFact context does not match immutable RequestRecord evidence")]
    CostFactContextMismatch,
    #[error("a non-billable UsageFact cannot have a billable CostFact")]
    CostFactUsageBillabilityMismatch,
    #[error("projection source fingerprint serialization failed")]
    FingerprintSerialization,
    #[error("cost analysis measure detail is invalid")]
    MeasureDetail(#[from] CostAnalysisMeasureDetailError),
}

#[derive(Serialize)]
struct SourceFingerprintMaterial<'a> {
    version: u8,
    request: &'a RequestProjectionSource,
    usage: &'a Option<UsageFact>,
    cost_fact: Option<&'a PersistedCostFact>,
    usd_cost_fact: Option<&'a PersistedUsdCostFact>,
    reported: Option<&'a ReportedCostEvidence>,
}

pub(crate) fn build_projection(
    snapshot: &CostAnalysisSourceSnapshot,
    projection_epoch: i64,
    projected_at: i64,
) -> Result<ProjectedCostAnalysisRequest, ProjectionBuildError> {
    if projection_epoch <= 0 {
        return Err(ProjectionBuildError::InvalidProjectionEpoch);
    }
    if projected_at < snapshot.request.persisted_at {
        return Err(ProjectionBuildError::InvalidProjectedAt);
    }
    validate_request_source(&snapshot.request)?;

    let cost_fact = match &snapshot.latest_cost_fact {
        LatestCostFactSource::Missing => None,
        LatestCostFactSource::Valid(cost_fact) => {
            validate_cost_fact(&snapshot.request, snapshot.usage.as_ref(), cost_fact)?;
            Some(cost_fact)
        }
        LatestCostFactSource::Corrupt => return Err(ProjectionBuildError::CorruptCostFact),
    };
    let usd_cost_fact = match &snapshot.latest_usd_cost_fact {
        LatestUsdCostFactSource::Missing => None,
        LatestUsdCostFactSource::Valid(usd_cost_fact) => {
            if usd_cost_fact.request_record_id != snapshot.request.request_record_id
                || usd_cost_fact.fact.request_record_id() != snapshot.request.request_record_id
            {
                return Err(ProjectionBuildError::UsdCostFactReferenceMismatch);
            }
            Some(usd_cost_fact)
        }
        LatestUsdCostFactSource::Corrupt => {
            return Err(ProjectionBuildError::CorruptUsdCostFact);
        }
    };
    if snapshot
        .reported
        .as_ref()
        .is_some_and(|reported| reported.request_record_id != snapshot.request.request_record_id)
    {
        return Err(ProjectionBuildError::ReportedCostReferenceMismatch);
    }

    let source_presence_mask = i16::from(snapshot.usage.is_some()) * USAGE_SOURCE_MASK
        | i16::from(cost_fact.is_some()) * COST_SOURCE_MASK
        | i16::from(snapshot.reported.is_some()) * REPORTED_SOURCE_MASK;
    let source_fingerprint = source_fingerprint(snapshot, cost_fact, usd_cost_fact)?;
    let cost_event_at = snapshot.request.received_at;
    let upstream_dispatched = snapshot.request.upstream_request_sent_at.is_some();
    let usage = snapshot.usage.as_ref();
    let fact = cost_fact.map(|value| &value.fact);
    let context = fact.and_then(|value| value.context());
    let calculated = fact.and_then(|value| value.calculated());
    let known_subtotal = fact.and_then(|value| value.known_subtotal());
    let local_currency_code = calculated
        .map(|money| money.currency.as_str().to_string())
        .or_else(|| known_subtotal.map(|money| money.currency.as_str().to_string()))
        .or_else(|| {
            context
                .and_then(|context| context.version.as_ref())
                .map(|version| version.currency.as_str().to_string())
        });

    let parent = CostAnalysisRequestProjectionRow {
        request_record_id: snapshot.request.request_record_id,
        projection_epoch,
        source_presence_mask,
        source_fingerprint,
        source_changed_at: usd_cost_fact
            .map(|value| value.fact.created_at())
            .into_iter()
            .chain(std::iter::once(snapshot.request.persisted_at))
            .max()
            .expect("request persisted_at is always present"),
        projected_at,
        cost_event_at,
        api_key_id: snapshot.request.api_key_id,
        provider_id: snapshot.request.provider_id,
        model_id: snapshot.request.model_id,
        source_id: snapshot.request.source_id,
        logical_model_id: snapshot.request.logical_model_id,
        requested_model_namespace: snapshot.request.requested_model_namespace.clone(),
        requested_model_variant: snapshot.request.requested_model_variant.clone(),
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
        usage_billability: usage.map(|value| encode_billability(value.billability())),
        usage_completeness: usage.map(|value| encode_completeness(value.completeness())),
        usage_finality: usage.map(|value| encode_finality(value.finality())),
        rating_status: fact.map(|value| rating_status_name(value.status()).into()),
        local_currency_code,
    };

    let reported = reported_shape(snapshot.reported.as_ref());
    let gaps = build_gaps(snapshot, cost_fact, &parent, reported.0, reported.1);
    let local_context = context.map(|context| CostAnalysisLocalContextV1 {
        context_state: context.state,
        rate_card_id: context.binding.map(|binding| binding.rate_card_id),
        rate_card_version_id: context.version.as_ref().map(|version| version.version_id),
        selected_price_profile: context.selected_profile,
        pricing_adjustment_id: context.adjustment.map(|adjustment| adjustment.id),
    });
    let detail = CostAnalysisMeasureDetailV1::try_new(local_context, gaps)?;
    let encoded_detail = encode_cost_analysis_measure_detail(&detail)?;

    let token_uncached_input = usage_pair(usage, UsageField::Meter(UsageMeter::TokenUncachedInput));
    let token_cache_write = usage_pair(usage, UsageField::Meter(UsageMeter::TokenCacheWrite));
    let token_cache_read = usage_pair(usage, UsageField::Meter(UsageMeter::TokenCacheRead));
    let token_output = usage_pair(usage, UsageField::Meter(UsageMeter::TokenOutput));
    let image_input_count = usage_pair(usage, UsageField::Meter(UsageMeter::ImageInputCount));
    let image_output_count = usage_pair(usage, UsageField::Meter(UsageMeter::ImageOutputCount));
    let reasoning_output_tokens = usage_pair(
        usage,
        UsageField::Detail(UsageDetail::ReasoningOutputTokens),
    );
    let image_input_tokens = usage_pair(usage, UsageField::Detail(UsageDetail::ImageInputTokens));
    let image_output_tokens = usage_pair(usage, UsageField::Detail(UsageDetail::ImageOutputTokens));
    let measure = CostAnalysisMeasureProjectionRow {
        request_record_id: parent.request_record_id,
        token_uncached_input_quantity: token_uncached_input.0,
        token_uncached_input_source: token_uncached_input.1,
        token_cache_write_quantity: token_cache_write.0,
        token_cache_write_source: token_cache_write.1,
        token_cache_read_quantity: token_cache_read.0,
        token_cache_read_source: token_cache_read.1,
        token_output_quantity: token_output.0,
        token_output_source: token_output.1,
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
        calculated_amount_picos: calculated.map(|money| money.amount_picos),
        known_subtotal_amount_picos: known_subtotal.map(|money| money.amount_picos),
        reported_profile: reported_profile_name(reported.0).into(),
        reported_state: reported_state_name(reported.0, reported.1).into(),
        reported_currency_code: (reported.0 != ReportedCostProfile::None)
            .then(|| "USD".to_string()),
        reported_amount_picos: snapshot
            .reported
            .as_ref()
            .and_then(|value| value.evidence.amount())
            .map(|amount| amount.amount_picos()),
        detail_schema_version: i16::try_from(COST_ANALYSIS_MEASURE_DETAIL_SCHEMA_VERSION_V1)
            .expect("measure detail schema version fits SMALLINT"),
        detail_sha256: encoded_detail.digest().as_bytes().to_vec(),
        detail_payload: encoded_detail.payload().to_string(),
        usd_coverage: usd_cost_fact
            .map(|value| usd_coverage_name(value.fact.source().coverage()).to_string()),
        usd_amount_picos: usd_cost_fact.map(|value| value.fact.usd_amount_picos()),
        usd_capture_source: usd_cost_fact
            .map(|value| usd_capture_source_name(value.fact.capture_source()).to_string()),
    };

    Ok(ProjectedCostAnalysisRequest { parent, measure })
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
        || request.api_key_version_id <= 0
        || request.api_key_credential_id <= 0
        || [
            request.provider_id,
            request.provider_version_id,
            request.model_id,
            request.model_version_id,
            request.source_id,
            request.source_version_id,
            request.provider_credential_id,
            request.logical_model_id,
            request.logical_model_version_id,
        ]
        .into_iter()
        .flatten()
        .any(|value| value <= 0)
        || request.received_at < 0
        || request.persisted_at < request.received_at
        || request
            .upstream_request_sent_at
            .is_some_and(|value| value < request.received_at || value > request.persisted_at)
        || request.evidence_content_sha256.len() != 32
        || !valid_request_id
        || !matches!(
            request.requested_model_namespace.as_str(),
            "PHYSICAL" | "LOGICAL"
        )
        || !matches!(request.requested_model_variant.as_str(), "BASE" | "SUFFIX")
    {
        return Err(ProjectionBuildError::InvalidRequestSource);
    }
    Ok(())
}

fn validate_cost_fact(
    request: &RequestProjectionSource,
    usage: Option<&UsageFact>,
    cost_fact: &PersistedCostFact,
) -> Result<(), ProjectionBuildError> {
    if cost_fact.request_record_id != request.request_record_id {
        return Err(ProjectionBuildError::CostFactReferenceMismatch);
    }
    if let Some(context) = cost_fact.fact.context() {
        if Some(context.pricing_at) != request.upstream_request_sent_at
            || request.provider_id != Some(context.provider_id)
            || request.model_id != Some(context.model_id)
            || request.source_id != Some(context.upstream_source_id)
            || context
                .version
                .as_ref()
                .is_some_and(|version| request.model_kind != Some(version.model_kind))
        {
            return Err(ProjectionBuildError::CostFactContextMismatch);
        }
    } else if request.upstream_request_sent_at.is_some()
        && cost_fact.fact.status() != RatingStatus::NotBillable
    {
        return Err(ProjectionBuildError::CostFactContextMismatch);
    }
    if usage.is_some_and(|usage| usage.billability() == UsageBillability::NotBillable)
        && cost_fact.fact.status() != RatingStatus::NotBillable
    {
        return Err(ProjectionBuildError::CostFactUsageBillabilityMismatch);
    }
    Ok(())
}

fn source_fingerprint(
    snapshot: &CostAnalysisSourceSnapshot,
    cost_fact: Option<&PersistedCostFact>,
    usd_cost_fact: Option<&PersistedUsdCostFact>,
) -> Result<Vec<u8>, ProjectionBuildError> {
    let encoded = serde_json::to_vec(&SourceFingerprintMaterial {
        version: SOURCE_FINGERPRINT_VERSION,
        request: &snapshot.request,
        usage: &snapshot.usage,
        cost_fact,
        usd_cost_fact,
        reported: snapshot.reported.as_ref().map(|value| &value.evidence),
    })
    .map_err(|_| ProjectionBuildError::FingerprintSerialization)?;
    Ok(Sha256::digest(encoded).to_vec())
}

const fn usd_coverage_name(value: UsdCostCoverage) -> &'static str {
    match value {
        UsdCostCoverage::Complete => "COMPLETE",
        UsdCostCoverage::Partial => "PARTIAL",
        UsdCostCoverage::Unknown => "UNKNOWN",
    }
}

const fn usd_capture_source_name(value: UsdCaptureSource) -> &'static str {
    match value {
        UsdCaptureSource::Realtime => "REALTIME",
        UsdCaptureSource::HistoricalBackfill => "HISTORICAL_BACKFILL",
    }
}

fn reported_shape(
    reported: Option<&PersistedReportedCostEvidence>,
) -> (ReportedCostProfile, ReportedCostState) {
    reported.map_or(
        (ReportedCostProfile::None, ReportedCostState::Absent),
        |value| (value.evidence.profile(), value.evidence.state()),
    )
}

fn build_gaps(
    snapshot: &CostAnalysisSourceSnapshot,
    cost_fact: Option<&PersistedCostFact>,
    parent: &CostAnalysisRequestProjectionRow,
    reported_profile: ReportedCostProfile,
    reported_state: ReportedCostState,
) -> Vec<CostAnalysisGapV1> {
    let mut gaps = Vec::new();
    if parent.upstream_dispatched && cost_fact.is_none() {
        gaps.push(gap(
            CostAnalysisGapCodeV1::RatingEvidenceMissing,
            None,
            None,
            "dispatched request has no CostFact evidence",
        ));
    }
    if parent.upstream_dispatched && snapshot.usage.is_none() {
        gaps.push(gap(
            CostAnalysisGapCodeV1::UsageEvidenceMissing,
            None,
            None,
            "dispatched request has no UsageFact evidence",
        ));
    }
    if let Some(cost_fact) = cost_fact {
        gaps.extend(cost_fact.fact.issues().iter().map(|issue| {
            let pricing_rule_ref = issue
                .price_profile
                .zip(issue.band_ordinal)
                .zip(issue.price_item_ordinal)
                .zip(issue.meter)
                .map(|(((profile, band_ordinal), item_ordinal), meter)| {
                    CostAnalysisPricingRuleRefV1 {
                        profile,
                        band_ordinal,
                        item_ordinal,
                        meter,
                    }
                });
            CostAnalysisGapV1 {
                code: map_rating_issue_code(issue.code),
                meter: issue.meter,
                pricing_rule_ref,
                safe_message: issue.safe_message.clone(),
            }
        }));
    }
    match (reported_profile, reported_state) {
        (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Absent) => gaps.push(gap(
            CostAnalysisGapCodeV1::ReportedCostMissing,
            None,
            None,
            "configured producer returned no reported cost",
        )),
        (ReportedCostProfile::OpenrouterUsageCostUsd, ReportedCostState::Invalid) => {
            gaps.push(gap(
                CostAnalysisGapCodeV1::ReportedCostInvalid,
                None,
                None,
                "configured producer returned invalid reported cost",
            ))
        }
        _ => {}
    }
    if reported_profile != ReportedCostProfile::None
        && reported_state == ReportedCostState::Reported
        && parent
            .local_currency_code
            .as_deref()
            .is_some_and(|currency| currency != "USD")
    {
        gaps.push(gap(
            CostAnalysisGapCodeV1::ReportedCurrencyMismatch,
            None,
            None,
            "local and reported cost currencies differ",
        ));
    }
    gaps
}

fn gap(
    code: CostAnalysisGapCodeV1,
    meter: Option<UsageMeter>,
    pricing_rule_ref: Option<CostAnalysisPricingRuleRefV1>,
    safe_message: &str,
) -> CostAnalysisGapV1 {
    CostAnalysisGapV1 {
        code,
        meter,
        pricing_rule_ref,
        safe_message: Some(safe_message.to_string()),
    }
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

const fn reported_profile_name(value: ReportedCostProfile) -> &'static str {
    match value {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}

const fn reported_state_name(
    profile: ReportedCostProfile,
    state: ReportedCostState,
) -> &'static str {
    match (profile, state) {
        (ReportedCostProfile::None, _) => "NOT_CONFIGURED",
        (_, ReportedCostState::Absent) => "ABSENT",
        (_, ReportedCostState::Invalid) => "INVALID",
        (_, ReportedCostState::Reported) => "REPORTED",
    }
}

const fn map_rating_issue_code(value: RatingIssueCode) -> CostAnalysisGapCodeV1 {
    match value {
        RatingIssueCode::MissingBinding => CostAnalysisGapCodeV1::MissingBinding,
        RatingIssueCode::MissingEffectiveVersion => CostAnalysisGapCodeV1::MissingEffectiveVersion,
        RatingIssueCode::MissingUsage => CostAnalysisGapCodeV1::MissingUsage,
        RatingIssueCode::MissingPrice => CostAnalysisGapCodeV1::MissingPrice,
        RatingIssueCode::TierBasisUnavailable => CostAnalysisGapCodeV1::TierBasisUnavailable,
        RatingIssueCode::Overflow => CostAnalysisGapCodeV1::Overflow,
        RatingIssueCode::ContextResolutionFailed => CostAnalysisGapCodeV1::ContextResolutionFailed,
        RatingIssueCode::InternalRatingFailure => CostAnalysisGapCodeV1::InternalRatingFailure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::cost::rating::RatingFingerprint;
    use cyder_domain::cost::{
        UsdCaptureSource, UsdCostCoverage, UsdCostFact, UsdSourceCost, UsdValuation,
        rate_card::CurrencyCode,
    };
    use cyder_domain::enums::{RequestOperation, RequestRecordStatus};

    fn source() -> CostAnalysisSourceSnapshot {
        CostAnalysisSourceSnapshot {
            request: RequestProjectionSource {
                request_record_id: 75,
                request_id: "75a90000-0000-4000-8000-000000000075".into(),
                api_key_id: 1,
                api_key_version_id: 2,
                api_key_credential_id: 3,
                provider_id: Some(4),
                provider_version_id: Some(5),
                model_id: Some(6),
                model_version_id: Some(7),
                source_id: Some(8),
                source_version_id: Some(9),
                provider_credential_id: Some(10),
                logical_model_id: None,
                logical_model_version_id: None,
                operation: RequestOperation::Generation,
                downstream_protocol: DownstreamProtocol::Openai,
                upstream_protocol: Some(UpstreamProtocol::Openai),
                model_kind: Some(ModelKind::Chat),
                requested_model_namespace: "PHYSICAL".into(),
                requested_model_variant: "BASE".into(),
                requested_model_name: Some("provider/model".into()),
                request_status: RequestRecordStatus::Success,
                received_at: 100,
                persisted_at: 120,
                upstream_request_sent_at: Some(105),
                evidence_content_sha256: vec![7; 32],
            },
            usage: None,
            latest_cost_fact: LatestCostFactSource::Missing,
            latest_usd_cost_fact: LatestUsdCostFactSource::Missing,
            reported: None,
        }
    }

    fn usd_fact() -> PersistedUsdCostFact {
        let source = UsdSourceCost::try_new(
            UsdCostCoverage::Complete,
            Some(CurrencyCode::parse("USD").unwrap()),
            Some(123_456),
            105,
            RatingFingerprint::from_bytes([4; 32]),
            [5; 32],
        )
        .unwrap();
        let valuation = UsdValuation::from_source(
            &source,
            Some(cyder_domain::cost::UsdFxSnapshot::same_currency(105).unwrap()),
        )
        .unwrap();
        PersistedUsdCostFact {
            request_record_id: 75,
            fact: UsdCostFact::try_new(
                75,
                source,
                valuation,
                UsdCaptureSource::HistoricalBackfill,
                150,
            )
            .unwrap(),
        }
    }

    #[test]
    fn absent_optional_facts_have_zero_mask_stable_hash_and_received_time() {
        let first = build_projection(&source(), 2, 130).unwrap();
        let replay = build_projection(&source(), 2, 999).unwrap();
        assert_eq!(first.parent.source_presence_mask, 0);
        assert_eq!(
            first.parent.source_fingerprint,
            replay.parent.source_fingerprint
        );
        assert_eq!(first.parent.source_fingerprint.len(), 32);
        assert_eq!(first.parent.source_changed_at, 120);
        assert_eq!(first.parent.cost_event_at, 100);
        assert_eq!(first.measure.reported_state, "NOT_CONFIGURED");
        assert_eq!(first.measure.reported_currency_code, None);
        assert!(!first.measure.detail_payload.contains("provider/model"));
    }

    #[test]
    fn saved_usd_fact_changes_binding_and_is_projected_with_received_time() {
        let without_usd = build_projection(&source(), 2, 200).unwrap();
        let mut with_usd = source();
        with_usd.latest_usd_cost_fact = LatestUsdCostFactSource::Valid(usd_fact());
        let with_usd = build_projection(&with_usd, 2, 200).unwrap();

        assert_eq!(with_usd.parent.cost_event_at, 100);
        assert_eq!(with_usd.parent.source_changed_at, 150);
        assert_ne!(
            with_usd.parent.source_fingerprint,
            without_usd.parent.source_fingerprint
        );
        assert_eq!(with_usd.measure.usd_coverage.as_deref(), Some("COMPLETE"));
        assert_eq!(with_usd.measure.usd_amount_picos, Some(123_456));
        assert_eq!(
            with_usd.measure.usd_capture_source.as_deref(),
            Some("HISTORICAL_BACKFILL")
        );
    }
}
