import type { ModelKind } from "./models";

export type CardState = "ACTIVE" | "ARCHIVED";
export type VersionState = "DRAFT" | "PUBLISHED" | "CANCELLED";
export type VersionPhase =
  | "DRAFT"
  | "FUTURE"
  | "CURRENT"
  | "HISTORICAL"
  | "CANCELLED";
export type ChargeTrigger = "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED";
export type RequestOutcome =
  | "UPSTREAM_SUCCESS"
  | "UPSTREAM_DISPATCHED_ONLY";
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
  | "DRAFT_PRESENT"
  | "RELOAD_ON_REVISION_CONFLICT";
export type ModelRateCardWarning = "NO_EFFECTIVE_VERSION";
export type RateCardVersionFeature =
  | "HAS_DRAFT"
  | "HAS_CURRENT"
  | "HAS_FUTURE"
  | "HAS_HISTORY"
  | "NO_PUBLISHED";
export type RateCardBindingState = "BOUND" | "UNBOUND";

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

export interface TouWindow {
  weekday: number;
  start_minute: number;
  end_minute: number;
  multiplier_ppm: number;
}

export interface RateCardConfig {
  effective_from: number | null;
  base: PriceBand | null;
  tiers: PriceBand[];
  tou_windows: TouWindow[];
}

export interface RateCardVersionSummary {
  id: number;
  version_number: number;
  state: VersionState;
  phase: VersionPhase;
  revision: number;
  effective_from: number | null;
}

export interface RateCardVersionDetail extends RateCardVersionSummary {
  config: RateCardConfig;
}

export interface RateCardBindingDetail {
  model_id: number;
  revision: number;
  created_at: number;
  updated_at: number;
}

export interface RateCardSummary {
  id: number;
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
  draft: RateCardVersionSummary | null;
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

export interface UpdateRateCardPayload {
  expected_card_revision: number;
  name: string;
  description: string | null;
}

export interface CardRevisionPayload {
  expected_card_revision: number;
}

export interface DraftRevisionPayload extends CardRevisionPayload {
  expected_draft_revision: number;
}

export interface CreateDraftPayload extends CardRevisionPayload {
  source_version_id: number;
}

export interface ReplaceDraftPayload extends RateCardConfig {
  expected_draft_revision: number;
}

export interface CopyRateCardPayload {
  source_version_id: number;
  expected_source_draft_revision: number | null;
  name: string;
  description: string | null;
}

export type UsageSample = Partial<Record<UsageMeter, number | null>>;

interface PreviewRequestCommon {
  version_id: number;
  usage?: UsageSample;
  pricing_at?: number | null;
  request_outcome: RequestOutcome;
}

export interface PersistedVersionPreviewRequest extends PreviewRequestCommon {
  source: "PERSISTED_VERSION";
  expected_draft_revision?: number | null;
}

export interface InlineDraftPreviewRequest
  extends PreviewRequestCommon,
    RateCardConfig {
  source: "INLINE_DRAFT";
  rate_card_id: number;
  version_number: number;
  version_revision: number;
  model_kind: ModelKind;
  currency_code: string;
}

export type PreviewRateCardRequest =
  | PersistedVersionPreviewRequest
  | InlineDraftPreviewRequest;

export type PricingCoverage = "REQUEST_ONLY" | "USAGE_AWARE";
export type PricingIssueKind =
  | "missing_price"
  | "missing_usage"
  | "tier_basis_unavailable"
  | "overflow";
export type OverflowStage =
  | "TIER_BASIS"
  | "USAGE_TIMES_AMOUNT"
  | "TOU_MULTIPLIER"
  | "PROMOTION_MULTIPLIER"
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

export interface TouMatch extends TouWindow {}

export interface PricingFormulaTerms {
  usage_quantity: number;
  quoted_amount_picos: number;
  pricing_quantity: number;
  tou_multiplier_ppm: number;
  promotion_multiplier_ppm: number;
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
  source: "PERSISTED_VERSION" | "INLINE_DRAFT";
  version_state: VersionState;
  rate_card_id: number;
  version_id: number;
  version_number: number;
  currency: string;
  pricing_at: number;
  coverage: PricingCoverage;
  complete: boolean;
  tier_basis_total_input_tokens: number | null;
  selected_band: SelectedPriceBand | null;
  matched_tou: TouMatch | null;
  tou_multiplier_ppm: number;
  promotion_multiplier_ppm: number;
  lines: PricingLine[];
  total_amount_picos: number | null;
  issues: PricingIssue[];
}

export type BindingExpectation =
  | { kind: "UNBOUND" }
  | { kind: "BOUND"; revision: number };

export interface ModelRateCardSummary {
  rate_card_id: number;
  binding_revision: number;
  name: string;
  currency_code: string;
  state: CardState;
  current_version: RateCardVersionSummary | null;
  next_future_version: RateCardVersionSummary | null;
  warnings: RateCardWarning[];
}

export interface ModelRateCardBindingSummary {
  rate_card_id: number;
  revision: number;
}

export interface ModelRateCardMutationResult {
  model_id: number;
  previous_rate_card_id: number | null;
  binding: ModelRateCardBindingSummary | null;
  binding_changed: boolean;
  warnings: ModelRateCardWarning[];
  rate_card: RateCardSummary | null;
}

export interface SetModelRateCardPayload {
  rate_card_id: number;
  expected_binding: BindingExpectation;
  allow_no_effective_version?: boolean;
}

export interface UnbindModelRateCardPayload {
  expected_binding: BindingExpectation;
}

export interface QuickCreateModelRateCardPayload {
  expected_binding: BindingExpectation;
  name: string;
  description: string | null;
  currency_code: string;
  uncached_input_amount_picos: number;
  output_amount_picos: number;
  cache_write_amount_picos: number | null;
  cache_read_amount_picos: number | null;
}

export interface PublishModelRateCardPayload {
  rate_card_id: number;
  expected_card_revision: number;
  expected_draft_revision: number;
  expected_binding: BindingExpectation;
}

export interface DeleteRateCardResult {
  rate_card_id: number;
  card_revision: number;
}
