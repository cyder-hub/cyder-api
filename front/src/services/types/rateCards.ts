import type { AccountingMode, BillingScene, ModelBillingProfile } from "./models";

export type UsageMeasure = "TOKEN" | "IMAGE";
export type UsageDirection = "INPUT" | "OUTPUT" | "TOTAL";
export type UsageModality = "TEXT" | "IMAGE" | "ALL";
export type UsageCache =
  "NOT_APPLICABLE" | "UNCACHED" | "READ" | "WRITE" | "AGGREGATE";
export type UsagePurpose =
  | "STANDARD"
  | "REASONING"
  | "REFERENCE_IMAGE"
  | "MASK_IMAGE"
  | "FINAL_IMAGE"
  | "PROVIDER_TOTAL";
export type UsageObservationScope = "COMPONENT" | "INVOCATION";

export interface UsageQuantityKey {
  measure: UsageMeasure;
  direction: UsageDirection;
  modality: UsageModality;
  cache: UsageCache;
  purpose: UsagePurpose;
  scope: UsageObservationScope;
}

export type PriceSelector =
  { kind: "REQUEST_COUNT" } | { kind: "USAGE"; key: UsageQuantityKey };

export interface ImageSpecDimensions {
  pixel_size: boolean;
  resolution_tier: boolean;
  quality: boolean;
}

export interface SpecLabel {
  namespace: string;
  value: string;
}

export interface ImageSpecKey {
  width: number | null;
  height: number | null;
  resolution_tier: SpecLabel | null;
  quality: SpecLabel | null;
}

export interface ImageSpecPriceRow {
  spec: ImageSpecKey;
  amount_picos: string;
}

export type UnitPrice =
  | { mode: "FLAT"; amount_picos: string }
  | {
      mode: "SPEC_TABLE";
      dimensions: ImageSpecDimensions;
      rows: ImageSpecPriceRow[];
      unmatched_spec_default_price: string | null;
    };

export type ChargeTrigger = "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED";

export interface PriceItem {
  selector: PriceSelector;
  unit_price: UnitPrice;
  charge_trigger: ChargeTrigger | null;
}

export interface PriceBand {
  min_basis_quantity: string;
  items: PriceItem[];
}

export interface PriceProfile { tier_mode: "NONE" | "INPUT_TOTAL_TOKENS"; base: PriceBand; tiers: PriceBand[]; }
export interface PricingPayload {
  standard: PriceProfile | null;
  scheduled: { default_profile: PriceProfile; alternate_profile: PriceProfile } | null;
}
export interface RateCardVersionDetail {
  id: number;
  effective_from: number;
  schedule_id: number | null;
  pricing: PricingPayload;
  cancelled_at: number | null;
  cancellation_reason: string | null;
  created_at: number;
}

export interface RateCardDetail {
  id: number;
  name: string;
  description: string | null;
  scene: BillingScene;
  currency_code: string;
  revision: number;
  versions: RateCardVersionDetail[];
}

export type RateCardSummary = RateCardDetail;
export type RateCardListPage = RateCardDetail[];

export interface RateCardListQuery {
  name?: string;
  scene?: BillingScene;
  currency?: string;
}

export interface CreateRateCardPayload {
  name: string;
  description: string | null;
  scene: BillingScene;
  currency_code: string;
  effective_from: number;
  schedule_id: number | null;
  pricing: PricingPayload;
}

export interface CreateRateCardVersionPayload {
  expected_revision: number;
  effective_from: number;
  schedule_id: number | null;
  pricing: PricingPayload;
}

export interface CancelRateCardVersionPayload {
  expected_revision: number;
  cancellation_reason: string;
}

export type RateCardVersionPhase =
  "FUTURE" | "CURRENT" | "HISTORICAL" | "CANCELLED";

export interface RateCardVersionProjection {
  version: RateCardVersionDetail;
  phase: RateCardVersionPhase;
}

export interface UpdateModelBillingProfilePayload {
  expected_revision: number;
  accounting_mode: AccountingMode;
  rate_card_id: number | null;
}

export interface BillingSceneBindingView {
  scene: BillingScene;
  profile: ModelBillingProfile | null;
  rate_card: RateCardDetail | null;
}
