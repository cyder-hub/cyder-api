import type { ModelKind } from "./models";

export type CardState = "ACTIVE" | "ARCHIVED";
export type VersionPhase = "FUTURE" | "CURRENT" | "HISTORICAL" | "CANCELLED";
export type ChargeTrigger = "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED";
export type RequestOutcome = "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED_ONLY";
export type UsageMeter =
  | "token.uncached_input"
  | "token.cache_write"
  | "token.cache_read"
  | "token.output"
  | "request.count"
  | "image.input_count"
  | "image.output_count";
export type RateCardWarning =
  | "ARCHIVED"
  | "NO_CURRENT_VERSION"
  | "FUTURE_ONLY"
  | "RELOAD_ON_REVISION_CONFLICT";
export type ModelRateCardWarning = "NO_EFFECTIVE_VERSION" | "ARCHIVED_BINDING";
export type RateCardVersionFeature =
  | "HAS_CURRENT"
  | "HAS_FUTURE"
  | "HAS_HISTORY"
  | "NO_VERSION";
export type RateCardBindingState = "BOUND" | "UNBOUND";
export type PricingProfileKey = "STANDARD" | "DEFAULT" | "ALTERNATE";

export interface PriceItem {
  meter: UsageMeter;
  amount_picos: number;
  pricing_quantity: number;
  charge_trigger: ChargeTrigger | null;
}

export interface PriceBand {
  min_total_input_tokens: number;
  items: PriceItem[];
}

export interface PriceProfile {
  base: PriceBand;
  tiers: PriceBand[];
}

export type DaySelector =
  | { kind: "EVERY_DAY" }
  | { kind: "WEEKDAYS" }
  | { kind: "WEEKENDS" }
  | { kind: "EXPLICIT_DAYS"; weekdays: number[] };

export interface ScheduleWindow {
  day_selector: DaySelector;
  start_minute: number;
  end_minute: number;
}

export interface ScheduledPricing {
  default_profile: PriceProfile;
  alternate_profile: PriceProfile;
  timezone: string;
  windows: ScheduleWindow[];
}

export interface PricingPayload {
  standard: PriceProfile | null;
  scheduled: ScheduledPricing | null;
}

export interface RateCardVersionSummary {
  id: number;
  version_no: number;
  phase: VersionPhase;
  effective_from: number;
  pricing_schema_version: number;
  payload_hash: string;
  cancelled_at: number | null;
  cancellation_reason: string | null;
  created_at: number;
}

export interface RateCardVersionDetail extends RateCardVersionSummary {
  pricing: PricingPayload;
}

export interface RateCardBindingDetail {
  model_id: number;
  model_revision: number;
  billing_mode: "FREE" | "METERED";
}

export interface RateCardSummary {
  id: number;
  name_key: string;
  name: string;
  description: string | null;
  model_kind: ModelKind;
  currency_code: string;
  state: CardState;
  revision: number;
  created_at: number;
  updated_at: number;
  binding_count: number;
  current_version: RateCardVersionSummary | null;
  next_future_version: RateCardVersionSummary | null;
  warnings: RateCardWarning[];
}

export interface RateCardDetail extends RateCardSummary {
  versions: RateCardVersionDetail[];
  bindings: RateCardBindingDetail[];
}

export interface RateCardListPage {
  page: number;
  page_size: number;
  total: number;
  items: RateCardSummary[];
}

export interface RateCardListQuery {
  name?: string;
  model_kind?: ModelKind;
  currency?: string;
  state?: CardState;
  version_feature?: RateCardVersionFeature[];
  binding_state?: RateCardBindingState;
  model_id?: number;
  page?: number;
  page_size?: number;
}

export interface CreateRateCardPayload {
  name: string;
  description: string | null;
  model_kind: ModelKind;
  currency_code: string;
}

export interface CreateRateCardWithVersionPayload extends CreateRateCardPayload {
  effective_from: number;
  pricing_schema_version: 1;
  pricing: PricingPayload;
}

export interface UpdateRateCardPayload {
  expected_revision: number;
  name: string;
  description: string | null;
}

export interface CardRevisionPayload {
  expected_revision: number;
}

export interface CreateRateCardVersionPayload extends CardRevisionPayload {
  effective_from: number;
  pricing_schema_version: 1;
  pricing: PricingPayload;
}

export interface CancelRateCardVersionPayload extends CardRevisionPayload {
  cancellation_reason: string;
}

export type UsageSample = Partial<Record<UsageMeter, number | null>>;

export type PreviewRateCardRequest =
  | {
      source: "PERSISTED_VERSION";
      rate_card_id: number;
      version_id: number;
      usage?: UsageSample;
      pricing_at?: number | null;
      request_outcome: RequestOutcome;
    }
  | {
      source: "INLINE_PRICING";
      model_kind: ModelKind;
      currency_code: string;
      pricing_schema_version: 1;
      pricing: PricingPayload;
      usage?: UsageSample;
      pricing_at?: number | null;
      request_outcome: RequestOutcome;
    };

export type PricingCoverage = "REQUEST_ONLY" | "USAGE_AWARE";
export type PricingIssueKind =
  | "missing_price"
  | "missing_usage"
  | "tier_basis_unavailable"
  | "overflow";
export type OverflowStage =
  | "TIER_BASIS"
  | "USAGE_TIMES_AMOUNT"
  | "ADJUSTMENT_FACTOR"
  | "DENOMINATOR_QUANTITY"
  | "DENOMINATOR_SCALE"
  | "ROUNDED_AMOUNT"
  | "TOTAL_AMOUNT";

export interface PricingIssue {
  kind: PricingIssueKind;
  meter: UsageMeter | null;
  overflow_stage: OverflowStage | null;
}

export interface SelectedPriceBand {
  min_total_input_tokens: number;
  is_tier: boolean;
}

export interface PricingFormulaTerms {
  usage_quantity: number;
  quoted_amount_picos: number;
  pricing_quantity: number;
  adjustment_factor_ppm: number;
}

export interface PricingLine {
  meter: UsageMeter;
  observed_usage_quantity: number | null;
  charge_trigger: ChargeTrigger | null;
  trigger_matched: boolean | null;
  formula: PricingFormulaTerms | null;
  amount_picos: number | null;
}

export interface PricingPreviewResult {
  source: "PERSISTED_VERSION" | "INLINE_PRICING";
  rate_card_id: number | null;
  version_id: number | null;
  version_no: number | null;
  currency: string;
  pricing_at: number;
  selected_profile: PricingProfileKey;
  coverage: PricingCoverage;
  complete: boolean;
  tier_basis_total_input_tokens: number | null;
  selected_band: SelectedPriceBand | null;
  pricing_adjustment_id: number | null;
  adjustment_factor_ppm: number;
  lines: PricingLine[];
  total_amount_picos: number | null;
  issues: PricingIssue[];
}

export interface ModelRateCardSummary {
  rate_card_id: number;
  model_revision: number;
  name: string;
  currency_code: string;
  state: CardState;
  current_version: RateCardVersionSummary | null;
  next_future_version: RateCardVersionSummary | null;
  warnings: RateCardWarning[];
}

export interface ModelRateCardMutationResult {
  model_id: number;
  revision: number;
  current_rate_card_id: number | null;
  warnings: ModelRateCardWarning[];
  rate_card: RateCardSummary | null;
}

export interface UpdateModelRateCardPayload {
  expected_revision: number;
  billing_mode: "FREE" | "METERED";
  current_rate_card_id: number | null;
}

export interface DeleteRateCardResult {
  rate_card_id: number;
  deleted: true;
}
