import type { BillingMode, ModelKind } from "./models";
import type { PromotionSnapshot } from "./promotions";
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

export interface MoneyPicos {
  currency: string;
  amount_picos: number;
}

export interface FrozenPriceItem {
  meter: UsageMeter;
  amount_picos: number;
  pricing_quantity: number;
  charge_trigger: ChargeTrigger | null;
}

export interface FrozenPriceBand {
  min_total_input_tokens: number;
  items: FrozenPriceItem[];
}

export interface FrozenTouWindow {
  weekday: number;
  start_minute: number;
  end_minute: number;
  multiplier_ppm: number;
}

export interface FrozenRateCardConfig {
  effective_from: number;
  base: FrozenPriceBand;
  tiers: FrozenPriceBand[];
  tou_windows: FrozenTouWindow[];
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
  revision: number;
  model_kind: ModelKind;
  currency: string;
  effective_from: number;
  config: FrozenRateCardConfig;
}

export interface RatingContextSnapshot {
  pricing_at: number;
  provider_id: number;
  model_id: number;
  upstream_source_id: number;
  binding: RateCardBindingSnapshot | null;
  version: RateCardVersionSnapshot | null;
  promotion: PromotionSnapshot | null;
  state: RatingContextState;
}

export interface CostFactLine {
  ordinal: number;
  meter: UsageMeter;
  usage_quantity: number | null;
  usage_source: UsageEvidenceSource | null;
  band_min_total_input_tokens: number;
  band_is_tier: boolean;
  quoted_amount_picos: number;
  pricing_quantity: number;
  charge_trigger: ChargeTrigger | null;
  trigger_matched: boolean | null;
  tou_weekday: number | null;
  tou_start_minute: number | null;
  tou_end_minute: number | null;
  tou_multiplier_ppm: number;
  promotion_multiplier_ppm: number;
  currency: string;
  amount_picos: number;
}

export interface CostFactIssue {
  ordinal: number;
  code: CostFactIssueCode;
  meter: UsageMeter | null;
  rule_id: number | null;
  safe_message: string | null;
}

export interface CostFact {
  schema_version: 2;
  engine_version: 1;
  billing_mode: BillingMode;
  non_billable_reason: CostNonBillableReason | null;
  status: CostFactStatus;
  context: RatingContextSnapshot | null;
  calculated: MoneyPicos | null;
  known_subtotal: MoneyPicos | null;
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
  id: number;
  api_key_id: number;
  credit_account_id: number;
  fx_rate_fact_id: number;
  status: CreditSettlementStatus;
  source_currency: string | null;
  source_amount_picos: number | null;
  account_currency: "CNY" | "USD";
  converted_amount_picos: number | null;
  credit_transaction_id: number | null;
  unknown_exposure_delta: number;
  failure_reason: string | null;
  created_at: number;
}

export interface CostFactView {
  request_id: string;
  local: LocalCostFact | null;
  reported: ReportedCostEvidence | null;
  comparison: CostComparison;
  settlement: CreditSettlementView | null;
}
