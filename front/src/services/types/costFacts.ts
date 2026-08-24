import type { ModelKind } from "./models";
import type { PromotionSnapshot } from "./promotions";
import type { ReportedCostProfile } from "./providers";
import type { ChargeTrigger, UsageMeter } from "./rateCards";
import type { UsageEvidenceSource } from "./usage";

export type CostFactTrigger = "INITIAL" | "MANUAL_RERATE";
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
  schema_version: 1;
  engine_version: 1;
  trigger: CostFactTrigger;
  reason: string | null;
  status: CostFactStatus;
  context: RatingContextSnapshot | null;
  calculated: MoneyPicos | null;
  known_subtotal: MoneyPicos | null;
  lines: CostFactLine[];
  issues: CostFactIssue[];
  input_fingerprint: string;
}

export interface CostFactRevision {
  revision: number;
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

export interface CostFactHistory {
  request_id: string;
  latest: CostFactRevision | null;
  history: CostFactRevision[];
  reported: ReportedCostEvidence | null;
  comparison: CostComparison;
}

export interface RerateCostFactPayload {
  reason: string;
}

export interface RerateCostFactResult extends CostFactHistory {
  created: boolean;
}
