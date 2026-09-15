import type { BillingMode, ModelKind } from "./models";
import type { ReportedCostProfile } from "./providers";
import type { ChargeTrigger, UsageMeter } from "./rateCards";
import type { UsageEvidenceSource } from "./usage";

export type CostFactStatus =
  | "RATED"
  | "PARTIALLY_RATED"
  | "UNRATED"
  | "RATING_FAILED"
  | "NOT_BILLABLE";
export type CostFactIssueCode =
  | "MISSING_BINDING"
  | "MISSING_EFFECTIVE_VERSION"
  | "MISSING_USAGE"
  | "MISSING_PRICE"
  | "TIER_BASIS_UNAVAILABLE"
  | "OVERFLOW"
  | "CONTEXT_RESOLUTION_FAILED"
  | "INTERNAL_RATING_FAILURE";
export type RatingContextState =
  | "RESOLVED"
  | "MISSING_BINDING"
  | "MISSING_EFFECTIVE_VERSION"
  | "RESOLUTION_FAILED";
export type ReportedCostState = "ABSENT" | "REPORTED" | "INVALID";
export type CostNonBillableReason = "MODEL_FREE" | "COUNT_TOKENS";
export type CostComparisonState =
  | "COMPARABLE"
  | "DIFFERENCE_ONLY"
  | "INCOMPARABLE";
export type CostComparisonReason =
  | "LOCAL_ZERO"
  | "LOCAL_NOT_RATED"
  | "REPORTED_EVIDENCE_MISSING"
  | "REPORTED_ABSENT"
  | "REPORTED_INVALID"
  | "CURRENCY_MISMATCH";

export type UsdCostEvidenceStatus = "AVAILABLE" | "UNAVAILABLE" | "MISSING";
export type UsdCostCoverage = "COMPLETE" | "PARTIAL" | "UNKNOWN";
export type UsdCaptureSource = "REALTIME" | "HISTORICAL_BACKFILL";
export type UsdUnavailableReason =
  | "MISSING_SOURCE_COST"
  | "MISSING_FX"
  | "FX_LOOKUP_FAILED"
  | "CONVERSION_OVERFLOW";

export interface ExactRatio {
  numerator: string;
  denominator: string;
}

export interface UsdFxSnapshot {
  source_currency_code: string;
  ratio: ExactRatio;
  fact_id: number | null;
  observation_id: number | null;
  derivation: "DIRECT" | "INVERSE" | "CROSS" | null;
  provider: "ECB" | null;
  published_at: number | null;
  observed_at: number | null;
  effective_at: number | null;
}

export interface UsdSourceCost {
  coverage: UsdCostCoverage;
  currency_code: string | null;
  amount_picos: string | null;
  pricing_at: number;
  rating_fingerprint: string;
  detail_sha256: string;
}

export interface UsdCostFact {
  schema_version: number;
  request_record_id: number;
  source: UsdSourceCost;
  fx: UsdFxSnapshot;
  usd_amount_picos: string;
  capture_source: UsdCaptureSource;
  created_at: number;
}

export type UsdValuation =
  | {
      state: "AVAILABLE";
      coverage: UsdCostCoverage;
      source_currency_code: string;
      source_amount_picos: string;
      usd_amount_picos: string;
      fx: UsdFxSnapshot;
    }
  | {
      state: "UNAVAILABLE";
      coverage: UsdCostCoverage;
      source_currency_code: string | null;
      source_amount_picos: string | null;
      reason: UsdUnavailableReason;
      fx: UsdFxSnapshot | null;
    };

export interface UsdInitialCapture {
  source: UsdSourceCost;
  valuation: UsdValuation;
}

export interface UsdCostEvidence {
  status: UsdCostEvidenceStatus;
  fact: UsdCostFact | null;
  initial: UsdInitialCapture | null;
}

export interface MoneyPicos {
  currency: string;
  amount_picos: number;
}

export interface SelectedCostBand {
  profile: SelectedPriceProfile;
  band_ordinal: number;
  band: {
    min_total_input_tokens: number;
    items: Array<{
      meter: UsageMeter;
      amount_picos: number;
      pricing_quantity: number;
      charge_trigger: ChargeTrigger | null;
    }>;
  };
}

export interface CostAdjustmentMath {
  factor_ppm: number;
  unadjusted_subtotal_picos: number;
  adjusted_subtotal_picos: number;
}

export interface RateCardBindingSnapshot {
  model_id: number;
  revision: number;
  rate_card_id: number;
}

export interface RateCardVersionSnapshot {
  rate_card_id: number;
  version_id: number;
  version_number: number;
  model_kind: ModelKind;
  currency: string;
  effective_from: number;
}

export interface PricingAdjustmentSnapshot {
  id: number;
  model_id: number;
  factor_ppm: number;
  starts_at: number;
  effective_end: number;
}

export interface RatingContextSnapshot {
  pricing_at: number;
  provider_id: number;
  model_id: number;
  upstream_source_id: number;
  binding: RateCardBindingSnapshot | null;
  version: RateCardVersionSnapshot | null;
  adjustment: PricingAdjustmentSnapshot | null;
  selected_profile: SelectedPriceProfile | null;
  state: RatingContextState;
}

export type SelectedPriceProfile = "STANDARD" | "PERIODIC_ALTERNATE";

export interface CostFactLine {
  ordinal: number;
  meter: UsageMeter;
  usage_quantity: number | null;
  usage_source: UsageEvidenceSource | null;
  price_profile: SelectedPriceProfile;
  band_ordinal: number;
  band_min_total_input_tokens: number;
  price_item_ordinal: number;
  quoted_amount_picos: number;
  pricing_quantity: number;
  charge_trigger: ChargeTrigger | null;
  trigger_matched: boolean | null;
  adjustment_factor_ppm: number;
  unadjusted_amount_picos: number;
  currency: string;
  amount_picos: number;
}

export interface CostFactIssue {
  ordinal: number;
  code: CostFactIssueCode;
  meter: UsageMeter | null;
  price_profile: SelectedPriceProfile | null;
  band_ordinal: number | null;
  price_item_ordinal: number | null;
  safe_message: string | null;
}

export interface CostFact {
  schema_version: 2;
  engine_version: 2;
  billing_mode: BillingMode;
  non_billable_reason: CostNonBillableReason | null;
  status: CostFactStatus;
  context: RatingContextSnapshot | null;
  calculated: MoneyPicos | null;
  known_subtotal: MoneyPicos | null;
  selected_band: SelectedCostBand | null;
  adjustment_math: CostAdjustmentMath | null;
  lines: CostFactLine[];
  issues: CostFactIssue[];
  input_fingerprint: string;
}

export interface LocalCostFact {
  created_at: number;
  fact: CostFact;
}

export interface ReportedCostDetails {
  json: string;
  original_size_bytes: number;
  sha256: string;
  truncated: boolean;
}

export interface ReportedCostEvidence {
  profile: ReportedCostProfile;
  state: ReportedCostState;
  currency_code: string | null;
  amount_picos: number | null;
  raw_scalar: string | null;
  json_path: string | null;
  details: ReportedCostDetails | null;
  error_code: string | null;
  observed_at: number;
}

export interface CostComparison {
  state: CostComparisonState;
  difference_picos: number | null;
  difference_ratio: string | null;
  reason: CostComparisonReason | null;
}

export type CreditSettlementStatus =
  | "SETTLED"
  | "PARTIALLY_SETTLED"
  | "UNSETTLED";

export interface CreditSettlementView {
  request_record_id: number;
  schema_version: number;
  api_key_id: number;
  credit_account_id: number;
  fx_rate_fact_id: number;
  status: CreditSettlementStatus;
  account_currency: "CNY" | "USD";
  converted_amount_picos: number | null;
  failure_reason: string | null;
  created_at: number;
}

export interface CostFactView {
  request_id: string;
  local: LocalCostFact | null;
  reported: ReportedCostEvidence | null;
  comparison: CostComparison;
  settlement: CreditSettlementView | null;
  usd: UsdCostEvidence;
}
