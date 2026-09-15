use serde::{Deserialize, Serialize};

use {
    cyder_domain::cost::{
        UsdCaptureSource, UsdCostCoverage,
        analysis::{CostAnalysisFilter, CostAnalysisLogicalBucket, CostAnalysisTimeRange},
        rate_card::CurrencyCode,
        rating::{
            RatingContextState, RatingStatus, ReportedCostProfile, ReportedCostState,
            SelectedPriceProfile,
        },
    },
    cyder_domain::enums::{DownstreamProtocol, ModelKind, RequestRecordStatus, UpstreamProtocol},
    cyder_domain::logical_model::RequestedModelIdentity,
    cyder_domain::usage::{
        UsageBillability, UsageCompleteness, UsageDetail, UsageEvidenceSource, UsageFinality,
        UsageMeter,
    },
};

use super::{CostAnalysisBucket, CostAnalysisInterval};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisProjectionMode {
    Ready,
    Rebuilding,
    RebuildFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisProjectionHealth {
    Healthy,
    Degraded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisCurrencyScope {
    OverallCoverage,
    SingleCurrency,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum KnownCostContributionKind {
    CompleteRated,
    PartiallyRatedKnown,
    RatingFailedKnown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisGapCode {
    RatingEvidenceMissing,
    UsageEvidenceMissing,
    MissingBinding,
    MissingEffectiveVersion,
    MissingUsage,
    MissingPrice,
    TierBasisUnavailable,
    Overflow,
    ContextResolutionFailed,
    InternalRatingFailure,
    ReportedCostMissing,
    ReportedCostInvalid,
    ReportedCurrencyMismatch,
    ProjectionIntegrity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportedComparisonState {
    NotConfigured,
    NotComparable,
    Comparable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportedComparisonReason {
    ProducerNotConfigured,
    ReportedCostMissing,
    ReportedCostInvalid,
    LocalCostNotRated,
    LocalCurrencyUnavailable,
    CurrencyMismatch,
    Comparable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostAnalysisTopDimension {
    Provider,
    Model,
    ApiKey,
    Source,
    LogicalModel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReconciliationClassification {
    MissingProjection,
    FingerprintConflict,
    CorruptChild,
    InvalidReference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RebuildStartOutcome {
    Started,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisScopeRequest {
    pub range: CostAnalysisTimeRange,
    pub timezone: Option<String>,
    #[serde(default)]
    pub filters: CostAnalysisFilter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisFacetsRequest {
    pub scope: CostAnalysisScopeRequest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisQueryRequest {
    pub scope: CostAnalysisScopeRequest,
    pub interval: CostAnalysisInterval,
    pub top_n: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisRequestsRequest {
    pub scope: CostAnalysisScopeRequest,
    pub cursor: Option<String>,
    pub limit: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisExportPreviewRequest {
    pub scope: CostAnalysisScopeRequest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisExportRequest {
    pub scope: CostAnalysisScopeRequest,
    pub filter_fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisReconciliationRequest {
    pub range: CostAnalysisTimeRange,
    pub limit: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisRebuildRequest {}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisUsdBackfillRequest {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectionFreshness {
    pub source_watermark_at: Option<i64>,
    pub projected_watermark_at: Option<i64>,
    pub freshness_lag_ms: i64,
    pub generated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisStatus {
    pub mode: CostAnalysisProjectionMode,
    pub health: CostAnalysisProjectionHealth,
    pub active_epoch: i64,
    pub last_success_at: Option<i64>,
    pub last_reconciliation_at: Option<i64>,
    pub last_rebuild_started_at: Option<i64>,
    pub last_rebuild_completed_at: Option<i64>,
    pub last_observed_pending: u64,
    pub last_observed_scanned: u64,
    pub last_observed_repaired: u64,
    pub last_observed_failed: u64,
    pub consecutive_failures: u64,
    pub last_safe_error_code: Option<String>,
    pub freshness: ProjectionFreshness,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedCostAnalysisScope {
    pub range: CostAnalysisTimeRange,
    pub effective_timezone: String,
    pub filters: CostAnalysisFilter,
    pub currency_scope: CostAnalysisCurrencyScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FacetOption {
    pub id: i64,
    pub snapshot_label: String,
    pub request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicalFacetOption {
    pub id: i64,
    pub snapshot_label: String,
    pub exists: bool,
    pub request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrencyFacetOption {
    pub currency_code: CurrencyCode,
    pub request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisFacets {
    pub api_keys: Vec<FacetOption>,
    pub providers: Vec<FacetOption>,
    pub models: Vec<FacetOption>,
    pub sources: Vec<FacetOption>,
    pub logical_models: Vec<LogicalFacetOption>,
    pub direct_request_count: u64,
    pub unresolved_logical_request_count: u64,
    pub unknown_namespace_request_count: u64,
    pub currencies: Vec<CurrencyFacetOption>,
    pub unassigned_currency_request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisFacetsResponse {
    pub scope: NormalizedCostAnalysisScope,
    pub scan_count: u64,
    pub freshness: ProjectionFreshness,
    pub facets: CostAnalysisFacets,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestCoverageSummary {
    pub total_request_count: u64,
    pub dispatched_billable_request_count: u64,
    pub non_billable_request_count: u64,
    pub not_dispatched_request_count: u64,
    pub assigned_currency_request_count: u64,
    pub unassigned_currency_request_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RatingCoverageSummary {
    pub rated_request_count: u64,
    pub partially_rated_request_count: u64,
    pub unrated_request_count: u64,
    pub rating_failed_request_count: u64,
    pub rating_evidence_missing_request_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedCoverageSummary {
    pub configured_request_count: u64,
    pub valid_reported_request_count: u64,
    pub missing_reported_request_count: u64,
    pub invalid_reported_request_count: u64,
    pub comparable_request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownCostContribution {
    pub kind: KnownCostContributionKind,
    pub request_count: u64,
    pub amount_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostMoneySummary {
    pub currency_code: CurrencyCode,
    pub contributions: Vec<KnownCostContribution>,
    pub complete_cost_micros: i64,
    pub known_cost_micros: i64,
    pub average_rated_cost_micros: Option<i64>,
    pub known_cost_per_billable_request_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrencyPartitionSummary {
    pub currency_code: CurrencyCode,
    pub request_count: u64,
    pub rated_request_count: u64,
    pub known_cost_micros: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageAggregateValue {
    pub known_sum: Option<i64>,
    pub known_value_count: u64,
    pub applicable_value_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageMeterAggregate {
    pub meter: UsageMeter,
    pub value: UsageAggregateValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageDetailAggregate {
    pub detail: UsageDetail,
    pub value: UsageAggregateValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisTrendPoint {
    pub bucket: CostAnalysisBucket,
    pub request_count: u64,
    pub rated_request_count: u64,
    pub complete_cost_micros: Option<i64>,
    pub known_cost_micros: Option<i64>,
    pub usage_meters: Vec<UsageMeterAggregate>,
    pub usage_details: Vec<UsageDetailAggregate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "dimension",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum CostAnalysisTopRow {
    Provider {
        id: i64,
        snapshot_label: String,
        request_count: u64,
        rated_request_count: u64,
        known_cost_micros: i64,
    },
    Model {
        id: i64,
        snapshot_label: String,
        request_count: u64,
        rated_request_count: u64,
        known_cost_micros: i64,
    },
    ApiKey {
        id: i64,
        snapshot_label: String,
        request_count: u64,
        rated_request_count: u64,
        known_cost_micros: i64,
    },
    Source {
        id: i64,
        snapshot_label: String,
        request_count: u64,
        rated_request_count: u64,
        known_cost_micros: i64,
    },
    LogicalModel {
        bucket: CostAnalysisLogicalBucket,
        request_count: u64,
        rated_request_count: u64,
        known_cost_micros: i64,
    },
}

impl CostAnalysisTopRow {
    pub const fn dimension(&self) -> CostAnalysisTopDimension {
        match self {
            Self::Provider { .. } => CostAnalysisTopDimension::Provider,
            Self::Model { .. } => CostAnalysisTopDimension::Model,
            Self::ApiKey { .. } => CostAnalysisTopDimension::ApiKey,
            Self::Source { .. } => CostAnalysisTopDimension::Source,
            Self::LogicalModel { .. } => CostAnalysisTopDimension::LogicalModel,
        }
    }

    pub const fn known_cost_micros(&self) -> i64 {
        match self {
            Self::Provider {
                known_cost_micros, ..
            }
            | Self::Model {
                known_cost_micros, ..
            }
            | Self::ApiKey {
                known_cost_micros, ..
            }
            | Self::Source {
                known_cost_micros, ..
            }
            | Self::LogicalModel {
                known_cost_micros, ..
            } => *known_cost_micros,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GapDistributionRow {
    pub code: CostAnalysisGapCode,
    pub meter: Option<UsageMeter>,
    pub request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportedComparisonSummary {
    pub comparable_request_count: u64,
    pub local_cost_micros: i64,
    pub reported_cost_micros: i64,
    pub difference_micros: i64,
    pub absolute_difference_micros: i64,
    pub relative_difference_ppm: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisQueryResponse {
    pub scope: NormalizedCostAnalysisScope,
    pub scan_count: u64,
    pub freshness: ProjectionFreshness,
    pub request_coverage: RequestCoverageSummary,
    pub rating_coverage: RatingCoverageSummary,
    pub reported_coverage: ReportedCoverageSummary,
    pub by_currency: Vec<CurrencyPartitionSummary>,
    pub money: Option<CostMoneySummary>,
    pub usage_meters: Vec<UsageMeterAggregate>,
    pub usage_details: Vec<UsageDetailAggregate>,
    pub trend: Vec<CostAnalysisTrendPoint>,
    pub top: Vec<CostAnalysisTopRow>,
    pub gaps: Vec<GapDistributionRow>,
    pub reported_comparison: Option<ReportedComparisonSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodSummaryRequest {
    pub scope: CostAnalysisScopeRequest,
    pub interval: CostAnalysisInterval,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodMoney {
    pub currency_code: CurrencyCode,
    pub amount_picos: String,
    pub request_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodTrendPoint {
    pub bucket: CostAnalysisBucket,
    pub request_count: u64,
    pub token_count: Option<u64>,
    pub token_known_request_count: u64,
    pub original_costs: Vec<CostAnalysisPeriodMoney>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodTotals {
    pub request_count: u64,
    pub token_count: Option<u64>,
    pub token_known_request_count: u64,
    pub original_costs: Vec<CostAnalysisPeriodMoney>,
    pub usage_meters: Vec<UsageMeterAggregate>,
    pub usage_details: Vec<UsageDetailAggregate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "metric",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum CostAnalysisPeriodTopValue {
    Cost {
        original_costs: Vec<CostAnalysisPeriodMoney>,
    },
    Requests {
        request_count: u64,
    },
    Tokens {
        token_count: u64,
        request_count: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodTopRow {
    pub provider_id: i64,
    pub provider_name: String,
    pub model_id: i64,
    pub model_name: String,
    pub value: CostAnalysisPeriodTopValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodTop5 {
    pub cost: Vec<CostAnalysisPeriodTopRow>,
    pub requests: Vec<CostAnalysisPeriodTopRow>,
    pub tokens: Vec<CostAnalysisPeriodTopRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPeriodSummaryResponse {
    pub scope: NormalizedCostAnalysisScope,
    pub interval: CostAnalysisInterval,
    pub scan_count: u64,
    pub freshness: ProjectionFreshness,
    pub totals: CostAnalysisPeriodTotals,
    pub trend: Vec<CostAnalysisPeriodTrendPoint>,
    pub top: CostAnalysisPeriodTop5,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestUsageMeterValue {
    pub meter: UsageMeter,
    pub quantity: Option<i64>,
    pub source: Option<UsageEvidenceSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestUsageDetailValue {
    pub detail: UsageDetail,
    pub quantity: Option<i64>,
    pub source: Option<UsageEvidenceSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostGapDetail {
    pub ordinal: u16,
    pub code: CostAnalysisGapCode,
    pub meter: Option<UsageMeter>,
    pub pricing_rule_ref: Option<CostAnalysisPricingRuleRef>,
    pub safe_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisPricingRuleRef {
    pub profile: SelectedPriceProfile,
    pub band_ordinal: i16,
    pub item_ordinal: i16,
    pub meter: UsageMeter,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestLocalCostDetail {
    pub rating_status: Option<RatingStatus>,
    pub context_state: Option<RatingContextState>,
    pub currency_code: Option<CurrencyCode>,
    pub calculated_amount_picos: Option<i64>,
    pub known_subtotal_amount_picos: Option<i64>,
    pub rate_card_id: Option<i64>,
    pub rate_card_exists: bool,
    pub rate_card_version_id: Option<i64>,
    pub selected_price_profile: Option<SelectedPriceProfile>,
    pub pricing_adjustment_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestUsdCostDetail {
    pub coverage: Option<UsdCostCoverage>,
    pub amount_picos: Option<String>,
    pub capture_source: Option<UsdCaptureSource>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestReportedCostDetail {
    pub profile: ReportedCostProfile,
    pub state: ReportedCostState,
    pub currency_code: Option<CurrencyCode>,
    pub reported_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestReportedComparisonDetail {
    pub state: ReportedComparisonState,
    pub reason: ReportedComparisonReason,
    pub difference_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestLogicalModelSnapshot {
    pub id: i64,
    pub public_name: String,
    pub version_id: i64,
    pub version_no: i64,
    pub exists: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostRequestDetail {
    pub request_record_id: i64,
    pub request_id: String,
    pub cost_event_at: i64,
    pub received_at: i64,
    pub completed_at: i64,
    pub api_key_id: i64,
    pub api_key_name: String,
    pub api_key_prefix: String,
    pub api_key_last4: String,
    pub requested_model: RequestedModelIdentity,
    pub logical_model: Option<RequestLogicalModelSnapshot>,
    pub provider_id: Option<i64>,
    pub provider_name: Option<String>,
    pub provider_exists: bool,
    pub model_id: Option<i64>,
    pub model_public_name: Option<String>,
    pub model_exists: bool,
    pub source_id: Option<i64>,
    pub source_name: Option<String>,
    pub source_exists: bool,
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub model_kind: Option<ModelKind>,
    pub request_status: RequestRecordStatus,
    pub usage_billability: Option<UsageBillability>,
    pub usage_completeness: Option<UsageCompleteness>,
    pub usage_finality: Option<UsageFinality>,
    pub usage_meters: Vec<RequestUsageMeterValue>,
    pub usage_details: Vec<RequestUsageDetailValue>,
    pub local_cost: RequestLocalCostDetail,
    pub usd_cost: RequestUsdCostDetail,
    pub reported_cost: RequestReportedCostDetail,
    pub reported_comparison: RequestReportedComparisonDetail,
    pub gaps: Vec<CostGapDetail>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisRequestsResponse {
    pub scope: NormalizedCostAnalysisScope,
    pub freshness: ProjectionFreshness,
    pub items: Vec<CostRequestDetail>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisExportPreview {
    pub exact_row_count: u64,
    pub range: CostAnalysisTimeRange,
    pub effective_timezone: String,
    pub contains_sensitive_metadata: bool,
    pub filter_fingerprint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReconciliationCounts {
    pub scanned: u64,
    pub pending: u64,
    pub repaired: u64,
    pub failed: u64,
    pub missing_projection: u64,
    pub fingerprint_conflict: u64,
    pub corrupt_child: u64,
    pub invalid_reference: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisReconciliationResult {
    pub range: CostAnalysisTimeRange,
    pub limit: u16,
    pub dry_run: bool,
    pub counts: ReconciliationCounts,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisRebuildResult {
    pub outcome: RebuildStartOutcome,
    pub projection_epoch: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_enums_are_closed_and_filters_reject_unknown_fields() {
        assert_eq!(
            serde_json::from_str::<CostAnalysisProjectionMode>(r#""READY""#).unwrap(),
            CostAnalysisProjectionMode::Ready
        );
        assert!(serde_json::from_str::<CostAnalysisProjectionMode>(r#""PAUSED""#).is_err());
        assert!(serde_json::from_str::<ReportedComparisonState>(r#""UNKNOWN""#).is_err());
        assert!(serde_json::from_str::<CostAnalysisFilter>(r#"{"workspace_id":1}"#).is_err());
    }

    #[test]
    fn missing_money_and_explicit_zero_have_distinct_json_shapes() {
        let mut response = query_response_fixture();
        response.money = None;
        let overall = serde_json::to_value(&response).unwrap();
        assert!(overall["money"].is_null());

        response.money = Some(CostMoneySummary {
            currency_code: CurrencyCode::parse("USD").unwrap(),
            contributions: vec![KnownCostContribution {
                kind: KnownCostContributionKind::CompleteRated,
                request_count: 1,
                amount_micros: 0,
            }],
            complete_cost_micros: 0,
            known_cost_micros: 0,
            average_rated_cost_micros: Some(0),
            known_cost_per_billable_request_micros: Some(0),
        });
        let selected = serde_json::to_value(&response).unwrap();
        assert_eq!(selected["money"]["known_cost_micros"], 0);
        assert_eq!(selected["money"]["average_rated_cost_micros"], 0);
    }

    #[test]
    fn aggregate_contract_exposes_only_micros_while_detail_is_explicitly_picos() {
        let aggregate = serde_json::to_string(&query_response_fixture()).unwrap();
        assert!(!aggregate.contains("amount_picos"));
        assert!(!aggregate.contains("cost_picos"));

        let detail = serde_json::to_string(&RequestLocalCostDetail {
            rating_status: Some(RatingStatus::Rated),
            context_state: Some(RatingContextState::Resolved),
            currency_code: Some(CurrencyCode::parse("USD").unwrap()),
            calculated_amount_picos: Some(0),
            known_subtotal_amount_picos: Some(0),
            rate_card_id: Some(1),
            rate_card_exists: true,
            rate_card_version_id: Some(2),
            selected_price_profile: Some(SelectedPriceProfile::Standard),
            pricing_adjustment_id: None,
        })
        .unwrap();
        assert!(detail.contains("calculated_amount_picos"));
        assert!(!detail.contains(r#"\"amount\":"#));
    }

    #[test]
    fn r54_cost_top_logical_dimension_uses_a_strict_tagged_bucket() {
        let row = CostAnalysisTopRow::LogicalModel {
            bucket: CostAnalysisLogicalBucket::logical_model(7, "request-time label".into(), false)
                .unwrap(),
            request_count: 3,
            rated_request_count: 2,
            known_cost_micros: 11,
        };
        assert_eq!(
            serde_json::to_value(&row).unwrap(),
            serde_json::json!({
                "dimension": "LOGICAL_MODEL",
                "bucket": {
                    "kind": "LOGICAL_MODEL",
                    "logical_model_id": 7,
                    "snapshot_label": "request-time label",
                    "exists": false
                },
                "request_count": 3,
                "rated_request_count": 2,
                "known_cost_micros": 11
            })
        );
        assert!(
            serde_json::from_value::<CostAnalysisTopRow>(serde_json::json!({
                "dimension": "LOGICAL_MODEL",
                "bucket": {"kind": "DIRECT", "logical_model_id": 0},
                "request_count": 1,
                "rated_request_count": 0,
                "known_cost_micros": 0
            }))
            .is_err()
        );
    }

    fn query_response_fixture() -> CostAnalysisQueryResponse {
        CostAnalysisQueryResponse {
            scope: NormalizedCostAnalysisScope {
                range: CostAnalysisTimeRange::try_new(1, 2).unwrap(),
                effective_timezone: "UTC".to_string(),
                filters: CostAnalysisFilter::default(),
                currency_scope: CostAnalysisCurrencyScope::OverallCoverage,
            },
            scan_count: 0,
            freshness: ProjectionFreshness {
                source_watermark_at: None,
                projected_watermark_at: None,
                freshness_lag_ms: 0,
                generated_at: 1,
            },
            request_coverage: RequestCoverageSummary::default(),
            rating_coverage: RatingCoverageSummary::default(),
            reported_coverage: ReportedCoverageSummary::default(),
            by_currency: Vec::new(),
            money: None,
            usage_meters: Vec::new(),
            usage_details: Vec::new(),
            trend: Vec::new(),
            top: Vec::new(),
            gaps: Vec::new(),
            reported_comparison: None,
        }
    }
}
