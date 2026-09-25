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
  amount_picos: number;
}

export type UnitPrice =
  | { mode: "FLAT"; amount_picos: number; pricing_quantity: number }
  | {
      mode: "SPEC_TABLE";
      pricing_quantity: number;
      dimensions: ImageSpecDimensions;
      rows: ImageSpecPriceRow[];
      unmatched_spec_default_price: number | null;
    };

export type ChargeTrigger = "UPSTREAM_SUCCESS" | "UPSTREAM_DISPATCHED";

export interface PriceItem {
  selector: PriceSelector;
  unit_price: UnitPrice;
  charge_trigger: ChargeTrigger | null;
}

export interface PriceBand {
  min_basis_quantity: number;
  items: PriceItem[];
}

export interface PriceProfile {
  tier_basis: UsageQuantityKey | null;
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

export interface ScheduledPricingV3 {
  default_profile: PriceProfile;
  alternate_profile: PriceProfile;
  schedule_id: number;
}

export interface PricingPayloadV3 {
  standard: PriceProfile | null;
  scheduled: ScheduledPricingV3 | null;
}

interface RateCardVersionBase {
  id: number;
  version_no: number;
  effective_from: number;
  payload_hash: string;
  cancelled_at: number | null;
  cancellation_reason: string | null;
  created_at: number;
}

export type RateCardVersionDetail =
  | (RateCardVersionBase & { pricing_schema_version: 2; pricing: PricingPayload })
  | (RateCardVersionBase & { pricing_schema_version: 3; pricing: PricingPayloadV3 });

export interface RateCardDetail {
  id: number;
  name: string;
  description: string | null;
  scene: BillingScene;
  currency_code: string;
  revision: number;
  archived_at: number | null;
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
  pricing_schema_version: 3;
  name: string;
  description: string | null;
  scene: BillingScene;
  currency_code: string;
  effective_from: number;
  pricing: PricingPayloadV3;
}

export interface CreateRateCardVersionPayload {
  pricing_schema_version: 3;
  expected_revision: number;
  effective_from: number;
  pricing: PricingPayloadV3;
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

export type LegacyScheduleClass = "CURRENT" | "FUTURE" | "HISTORICAL" | "CANCELLED";
export interface LegacyScheduleDetail {
  rate_card_id: number;
  rate_card_name: string;
  rate_card_archived_at: number | null;
  version_id: number;
  version_no: number;
  effective_from: number;
  cancelled_at: number | null;
  classification: LegacyScheduleClass;
  bound_model_ids: number[];
  bound_model_count: number;
  rate_card_link: string;
}
export interface LegacyScheduleCheck {
  checked_at: number;
  scan_complete: boolean;
  rate_card_count: number;
  version_count: number;
  legacy_version_count: number;
  counts: Record<Lowercase<LegacyScheduleClass>, number>;
  blocking_count: number;
  configuration_transition_ready: boolean;
  details: LegacyScheduleDetail[];
}
