import type { ModelKind } from "./models";
import type { SelectedPriceProfile } from "./costFacts";
import type { ReportedCostProfile } from "./providers";
import type {
  DownstreamProtocol,
  HistoricalLogicalModel,
  RequestRecordStatus,
  RequestedModelIdentity,
  RequestedModelNamespace,
  RequestedModelVariant,
  UpstreamProtocol,
} from "./records";
import type { UsageMeter } from "./rateCards";
import type {
  UsageBillability,
  UsageCompleteness,
  UsageEvidenceSource,
  UsageFinality,
} from "./usage";

/** Aggregate monetary values are rounded once to 10^-6 currency units. */
export type CostAnalysisAmountMicros = number;
/** Signed aggregate difference in 10^-6 currency units. */
export type CostAnalysisSignedAmountMicros = number;
/** Request-level monetary evidence is expressed in exact 10^-12 currency units. */
export type CostAnalysisAmountPicos = number | null;
/** Signed request-level monetary difference in 10^-12 currency units. */
export type CostAnalysisSignedAmountPicos = number | null;

export type CostAnalysisProjectionMode =
  | "READY"
  | "REBUILDING"
  | "REBUILD_FAILED";
export type CostAnalysisProjectionHealth = "HEALTHY" | "DEGRADED";
export type CostAnalysisCurrencyScope =
  | "OVERALL_COVERAGE"
  | "SINGLE_CURRENCY";
export type CostAnalysisInterval =
  | "AUTO"
  | "MINUTE"
  | "HOUR"
  | "DAY"
  | "MONTH";
export type CostAnalysisPeriodInterval = "HOUR" | "DAY";
export type CostAnalysisBucketGranularity = Exclude<
  CostAnalysisInterval,
  "AUTO"
>;
export type CostAnalysisTopN = 5 | 10 | 20;
export type CostAnalysisKnownContributionKind =
  | "COMPLETE_RATED"
  | "PARTIALLY_RATED_KNOWN"
  | "RATING_FAILED_KNOWN";
export type CostAnalysisRatingStatus =
  | "RATED"
  | "PARTIALLY_RATED"
  | "UNRATED"
  | "RATING_FAILED"
  | "NOT_BILLABLE";
export type CostAnalysisRatingContextState =
  | "RESOLVED"
  | "MISSING_BINDING"
  | "MISSING_EFFECTIVE_VERSION"
  | "RESOLUTION_FAILED";
export type CostAnalysisGapCode =
  | "RATING_EVIDENCE_MISSING"
  | "USAGE_EVIDENCE_MISSING"
  | "MISSING_BINDING"
  | "MISSING_EFFECTIVE_VERSION"
  | "MISSING_USAGE"
  | "MISSING_PRICE"
  | "TIER_BASIS_UNAVAILABLE"
  | "OVERFLOW"
  | "CONTEXT_RESOLUTION_FAILED"
  | "INTERNAL_RATING_FAILURE"
  | "REPORTED_COST_MISSING"
  | "REPORTED_COST_INVALID"
  | "REPORTED_CURRENCY_MISMATCH"
  | "PROJECTION_INTEGRITY";
export type CostAnalysisUsageDetail =
  | "reasoning_output_tokens"
  | "image_input_tokens"
  | "image_output_tokens";
export type CostAnalysisTopDimension =
  | "PROVIDER"
  | "MODEL"
  | "API_KEY"
  | "SOURCE"
  | "LOGICAL_MODEL";
export type CostAnalysisReportedCostState =
  | "ABSENT"
  | "REPORTED"
  | "INVALID";
export type CostAnalysisReportedComparisonState =
  | "NOT_CONFIGURED"
  | "NOT_COMPARABLE"
  | "COMPARABLE";
export type CostAnalysisReportedComparisonReason =
  | "PRODUCER_NOT_CONFIGURED"
  | "REPORTED_COST_MISSING"
  | "REPORTED_COST_INVALID"
  | "LOCAL_COST_NOT_RATED"
  | "LOCAL_CURRENCY_UNAVAILABLE"
  | "CURRENCY_MISMATCH"
  | "COMPARABLE";
export type CostAnalysisRebuildStartOutcome = "STARTED";

export const COST_ANALYSIS_ERROR_CODES = {
  INVALID_REQUEST: 1001,
  INTERNAL: 1100,
  MANAGER_SESSION_MISSING: 1431,
  MANAGER_SESSION_INVALID: 1432,
  MANAGER_SESSION_EXPIRED: 1433,
  MANAGER_SESSION_REVOKED: 1434,
  MANAGER_REAUTH_REQUIRED: 1435,
  MANAGER_AUTH_UNAVAILABLE: 1436,
  QUERY_SCOPE_TOO_LARGE: 1517,
  PROJECTION_UNAVAILABLE: 1518,
  EXPORT_SCOPE_TOO_LARGE: 1519,
  REBUILD_IN_PROGRESS: 1520,
  AMOUNT_OUT_OF_RANGE: 1521,
  USD_BACKFILL_ALREADY_RUNNING: 1522,
  USD_BACKFILL_NO_WORK: 1523,
  USD_BACKFILL_SHUTTING_DOWN: 1524,
} as const;

export type CostAnalysisManagerErrorCode =
  (typeof COST_ANALYSIS_ERROR_CODES)[keyof typeof COST_ANALYSIS_ERROR_CODES];

export interface CostAnalysisManagerError {
  code: CostAnalysisManagerErrorCode;
  msg: string;
}

export interface CostAnalysisTimeRange {
  start_time: number;
  end_time: number;
}

export interface CostAnalysisFilter {
  api_key_id?: number | null;
  provider_id?: number | null;
  model_id?: number | null;
  source_id?: number | null;
  logical_model_id?: number | null;
  requested_model_namespace?: RequestedModelNamespace | null;
  requested_model_variant?: RequestedModelVariant | null;
  downstream_protocol?: DownstreamProtocol | null;
  upstream_protocol?: UpstreamProtocol | null;
  model_kind?: ModelKind | null;
  request_status?: RequestRecordStatus | null;
  usage_completeness?: UsageCompleteness | null;
  usage_finality?: UsageFinality | null;
  rating_status?: CostAnalysisRatingStatus | null;
  currency_code?: string | null;
}

export interface CostAnalysisScopeRequest {
  range: CostAnalysisTimeRange;
  timezone?: string | null;
  filters?: CostAnalysisFilter;
}

export interface CostAnalysisFacetsRequest {
  scope: CostAnalysisScopeRequest;
}

export interface CostAnalysisQueryRequest {
  scope: CostAnalysisScopeRequest;
  interval: CostAnalysisInterval;
  top_n: CostAnalysisTopN;
}

export interface CostAnalysisPeriodSummaryRequest {
  scope: CostAnalysisScopeRequest;
  interval: CostAnalysisPeriodInterval;
}

export interface CostAnalysisRequestsRequest {
  scope: CostAnalysisScopeRequest;
  cursor?: string | null;
  limit?: number | null;
}

export interface CostAnalysisExportPreviewRequest {
  scope: CostAnalysisScopeRequest;
}

export interface CostAnalysisExportRequest {
  scope: CostAnalysisScopeRequest;
  filter_fingerprint: string;
}

export interface CostAnalysisReconciliationRequest {
  range: CostAnalysisTimeRange;
  limit: number;
}

export type CostAnalysisRebuildRequest = Record<string, never>;

export type CostAnalysisUsdBackfillRequest = Record<string, never>;

export type CostUsdBackfillStatus =
  | "RUNNING"
  | "COMPLETED"
  | "INTERRUPTED"
  | "FAILED";

export interface CostUsdBackfillRun {
  run_id: string;
  status: CostUsdBackfillStatus;
  scan_upper_created_at: number;
  scan_upper_request_record_id: number;
  cursor_created_at: number | null;
  cursor_request_record_id: number | null;
  scanned_count: number;
  succeeded_count: number;
  skipped_count: number;
  failed_count: number;
  started_at: number;
  finished_at: number | null;
  error_code: string | null;
  updated_at: number;
}

export interface CostAnalysisProjectionFreshness {
  source_watermark_at: number | null;
  projected_watermark_at: number | null;
  freshness_lag_ms: number;
  generated_at: number;
}

export interface CostAnalysisStatus {
  mode: CostAnalysisProjectionMode;
  health: CostAnalysisProjectionHealth;
  active_epoch: number;
  last_success_at: number | null;
  last_reconciliation_at: number | null;
  last_rebuild_started_at: number | null;
  last_rebuild_completed_at: number | null;
  last_observed_pending: number;
  last_observed_scanned: number;
  last_observed_repaired: number;
  last_observed_failed: number;
  consecutive_failures: number;
  last_safe_error_code: string | null;
  freshness: CostAnalysisProjectionFreshness;
}

export interface NormalizedCostAnalysisScope {
  range: CostAnalysisTimeRange;
  effective_timezone: string;
  filters: CostAnalysisFilter;
  currency_scope: CostAnalysisCurrencyScope;
}

export interface CostAnalysisFacetOption {
  id: number;
  snapshot_label: string;
  request_count: number;
}

export interface CostAnalysisLogicalFacetOption extends CostAnalysisFacetOption {
  exists: boolean;
}

export interface CostAnalysisCurrencyFacetOption {
  currency_code: string;
  request_count: number;
}

export interface CostAnalysisFacets {
  api_keys: CostAnalysisFacetOption[];
  providers: CostAnalysisFacetOption[];
  models: CostAnalysisFacetOption[];
  sources: CostAnalysisFacetOption[];
  logical_models: CostAnalysisLogicalFacetOption[];
  direct_request_count: number;
  unresolved_logical_request_count: number;
  unknown_namespace_request_count: number;
  currencies: CostAnalysisCurrencyFacetOption[];
  unassigned_currency_request_count: number;
}

export interface CostAnalysisFacetsResponse {
  scope: NormalizedCostAnalysisScope;
  scan_count: number;
  freshness: CostAnalysisProjectionFreshness;
  facets: CostAnalysisFacets;
}

export interface CostAnalysisRequestCoverageSummary {
  total_request_count: number;
  dispatched_billable_request_count: number;
  non_billable_request_count: number;
  not_dispatched_request_count: number;
  assigned_currency_request_count: number;
  unassigned_currency_request_count: number;
}

export interface CostAnalysisRatingCoverageSummary {
  rated_request_count: number;
  partially_rated_request_count: number;
  unrated_request_count: number;
  rating_failed_request_count: number;
  rating_evidence_missing_request_count: number;
}

export interface CostAnalysisReportedCoverageSummary {
  configured_request_count: number;
  valid_reported_request_count: number;
  missing_reported_request_count: number;
  invalid_reported_request_count: number;
  comparable_request_count: number;
}

export interface CostAnalysisKnownContribution {
  kind: CostAnalysisKnownContributionKind;
  request_count: number;
  amount_micros: CostAnalysisAmountMicros;
}

export interface CostAnalysisMoneySummary {
  currency_code: string;
  contributions: CostAnalysisKnownContribution[];
  complete_cost_micros: CostAnalysisAmountMicros;
  known_cost_micros: CostAnalysisAmountMicros;
  average_rated_cost_micros: CostAnalysisAmountMicros | null;
  known_cost_per_billable_request_micros: CostAnalysisAmountMicros | null;
}

export interface CostAnalysisCurrencyPartitionSummary {
  currency_code: string;
  request_count: number;
  rated_request_count: number;
  known_cost_micros: CostAnalysisAmountMicros;
}

export interface CostAnalysisUsageAggregateValue {
  known_sum: number | null;
  known_value_count: number;
  applicable_value_count: number;
}

export interface CostAnalysisUsageMeterAggregate {
  meter: UsageMeter;
  value: CostAnalysisUsageAggregateValue;
}

export interface CostAnalysisUsageDetailAggregate {
  detail: CostAnalysisUsageDetail;
  value: CostAnalysisUsageAggregateValue;
}

export interface CostAnalysisBucket {
  bucket_start_ms: number;
  bucket_end_ms: number;
  local_start: string;
  local_end: string;
  utc_offset_seconds: number;
  partial_start: boolean;
  partial_end: boolean;
}

export interface CostAnalysisTrendPoint {
  bucket: CostAnalysisBucket;
  request_count: number;
  rated_request_count: number;
  complete_cost_micros: CostAnalysisAmountMicros | null;
  known_cost_micros: CostAnalysisAmountMicros | null;
  usage_meters: CostAnalysisUsageMeterAggregate[];
  usage_details: CostAnalysisUsageDetailAggregate[];
}

export type CostAnalysisPhysicalTopDimension = Exclude<
  CostAnalysisTopDimension,
  "LOGICAL_MODEL"
>;

export interface CostAnalysisPhysicalTopRow {
  dimension: CostAnalysisPhysicalTopDimension;
  id: number;
  snapshot_label: string;
  request_count: number;
  rated_request_count: number;
  known_cost_micros: CostAnalysisAmountMicros;
}

export type CostAnalysisLogicalBucket =
  | {
      kind: "LOGICAL_MODEL";
      logical_model_id: number;
      snapshot_label: string;
      exists: boolean;
    }
  | { kind: "DIRECT" }
  | { kind: "UNRESOLVED_LOGICAL" }
  | { kind: "UNKNOWN" };

export interface CostAnalysisLogicalTopRow {
  dimension: "LOGICAL_MODEL";
  bucket: CostAnalysisLogicalBucket;
  request_count: number;
  rated_request_count: number;
  known_cost_micros: CostAnalysisAmountMicros;
}

export type CostAnalysisTopRow =
  | CostAnalysisPhysicalTopRow
  | CostAnalysisLogicalTopRow;

export interface CostAnalysisGapDistributionRow {
  code: CostAnalysisGapCode;
  meter: UsageMeter | null;
  request_count: number;
}

export interface CostAnalysisReportedComparisonSummary {
  comparable_request_count: number;
  local_cost_micros: CostAnalysisAmountMicros;
  reported_cost_micros: CostAnalysisAmountMicros;
  difference_micros: CostAnalysisSignedAmountMicros;
  absolute_difference_micros: CostAnalysisAmountMicros;
  relative_difference_ppm: number | null;
}

export interface CostAnalysisQueryResponse {
  scope: NormalizedCostAnalysisScope;
  scan_count: number;
  freshness: CostAnalysisProjectionFreshness;
  request_coverage: CostAnalysisRequestCoverageSummary;
  rating_coverage: CostAnalysisRatingCoverageSummary;
  reported_coverage: CostAnalysisReportedCoverageSummary;
  by_currency: CostAnalysisCurrencyPartitionSummary[];
  money: CostAnalysisMoneySummary | null;
  usage_meters: CostAnalysisUsageMeterAggregate[];
  usage_details: CostAnalysisUsageDetailAggregate[];
  trend: CostAnalysisTrendPoint[];
  top: CostAnalysisTopRow[];
  gaps: CostAnalysisGapDistributionRow[];
  reported_comparison: CostAnalysisReportedComparisonSummary | null;
}

export interface CostAnalysisPeriodMoney {
  currency_code: string;
  amount_picos: string;
  request_count: number;
}

export interface CostAnalysisPeriodTrendPoint {
  bucket: CostAnalysisBucket;
  request_count: number;
  token_count: number | null;
  token_known_request_count: number;
  original_costs: CostAnalysisPeriodMoney[];
}

export interface CostAnalysisPeriodTotals {
  request_count: number;
  token_count: number | null;
  token_known_request_count: number;
  original_costs: CostAnalysisPeriodMoney[];
  usage_meters: CostAnalysisUsageMeterAggregate[];
  usage_details: CostAnalysisUsageDetailAggregate[];
}

export type CostAnalysisPeriodTopValue =
  | { metric: "COST"; original_costs: CostAnalysisPeriodMoney[] }
  | { metric: "REQUESTS"; request_count: number }
  | { metric: "TOKENS"; token_count: number; request_count: number };

export interface CostAnalysisPeriodTopRow {
  provider_id: number;
  provider_name: string;
  model_id: number;
  model_name: string;
  value: CostAnalysisPeriodTopValue;
}

export interface CostAnalysisPeriodTop5 {
  cost: CostAnalysisPeriodTopRow[];
  requests: CostAnalysisPeriodTopRow[];
  tokens: CostAnalysisPeriodTopRow[];
}

export interface CostAnalysisPeriodSummaryResponse {
  scope: NormalizedCostAnalysisScope;
  interval: CostAnalysisPeriodInterval;
  scan_count: number;
  freshness: CostAnalysisProjectionFreshness;
  totals: CostAnalysisPeriodTotals;
  trend: CostAnalysisPeriodTrendPoint[];
  top: CostAnalysisPeriodTop5;
}

export interface CostAnalysisRequestUsageMeterValue {
  meter: UsageMeter;
  quantity: number | null;
  source: UsageEvidenceSource | null;
}

export interface CostAnalysisRequestUsageDetailValue {
  detail: CostAnalysisUsageDetail;
  quantity: number | null;
  source: UsageEvidenceSource | null;
}

export interface CostAnalysisGapDetail {
  ordinal: number;
  code: CostAnalysisGapCode;
  meter: UsageMeter | null;
  pricing_rule_ref: CostAnalysisPricingRuleRef | null;
  safe_message: string | null;
}

export interface CostAnalysisPricingRuleRef {
  profile: SelectedPriceProfile;
  band_ordinal: number;
  item_ordinal: number;
  meter: UsageMeter;
}

export interface CostAnalysisRequestLocalCost {
  rating_status: CostAnalysisRatingStatus | null;
  context_state: CostAnalysisRatingContextState | null;
  currency_code: string | null;
  calculated_amount_picos: CostAnalysisAmountPicos;
  known_subtotal_amount_picos: CostAnalysisAmountPicos;
  rate_card_id: number | null;
  rate_card_exists: boolean;
  rate_card_version_id: number | null;
  selected_price_profile: SelectedPriceProfile | null;
  pricing_adjustment_id: number | null;
}

export type CostAnalysisUsdCoverage = "COMPLETE" | "PARTIAL";
export type CostAnalysisUsdCaptureSource = "REALTIME" | "HISTORICAL_BACKFILL";

export interface CostAnalysisRequestUsdCost {
  coverage: CostAnalysisUsdCoverage | null;
  amount_picos: string | null;
  capture_source: CostAnalysisUsdCaptureSource | null;
}

export interface CostAnalysisRequestReportedCost {
  profile: ReportedCostProfile;
  state: CostAnalysisReportedCostState;
  currency_code: string | null;
  reported_amount_picos: CostAnalysisAmountPicos;
}

export interface CostAnalysisRequestReportedComparison {
  state: CostAnalysisReportedComparisonState;
  reason: CostAnalysisReportedComparisonReason;
  difference_amount_picos: CostAnalysisSignedAmountPicos;
}

export interface CostAnalysisRequestDetail {
  request_record_id: number;
  request_id: string;
  cost_event_at: number;
  received_at: number;
  completed_at: number;
  api_key_id: number;
  api_key_name: string;
  api_key_prefix: string;
  api_key_last4: string;
  requested_model: RequestedModelIdentity;
  logical_model: HistoricalLogicalModel | null;
  provider_id: number | null;
  provider_name: string | null;
  provider_exists: boolean;
  model_id: number | null;
  model_public_name: string | null;
  model_exists: boolean;
  source_id: number | null;
  source_name: string | null;
  source_exists: boolean;
  downstream_protocol: DownstreamProtocol;
  upstream_protocol: UpstreamProtocol | null;
  model_kind: ModelKind | null;
  request_status: RequestRecordStatus;
  usage_billability: UsageBillability | null;
  usage_completeness: UsageCompleteness | null;
  usage_finality: UsageFinality | null;
  usage_meters: CostAnalysisRequestUsageMeterValue[];
  usage_details: CostAnalysisRequestUsageDetailValue[];
  local_cost: CostAnalysisRequestLocalCost;
  usd_cost: CostAnalysisRequestUsdCost;
  reported_cost: CostAnalysisRequestReportedCost;
  reported_comparison: CostAnalysisRequestReportedComparison;
  gaps: CostAnalysisGapDetail[];
}

export interface CostAnalysisRequestsResponse {
  scope: NormalizedCostAnalysisScope;
  freshness: CostAnalysisProjectionFreshness;
  items: CostAnalysisRequestDetail[];
  next_cursor: string | null;
}

export interface CostAnalysisExportPreview {
  exact_row_count: number;
  range: CostAnalysisTimeRange;
  effective_timezone: string;
  contains_sensitive_metadata: true;
  filter_fingerprint: string;
}

export interface CostAnalysisCsvDownload {
  blob: Blob;
  filename: string;
  content_type: string;
  content_length: number | null;
}

export interface CostAnalysisReconciliationCounts {
  scanned: number;
  pending: number;
  repaired: number;
  failed: number;
  missing_projection: number;
  fingerprint_conflict: number;
  corrupt_child: number;
  invalid_reference: number;
}

export interface CostAnalysisReconciliationResult {
  range: CostAnalysisTimeRange;
  limit: number;
  dry_run: boolean;
  counts: CostAnalysisReconciliationCounts;
}

export interface CostAnalysisRebuildResult {
  outcome: CostAnalysisRebuildStartOutcome;
  projection_epoch: number;
}
