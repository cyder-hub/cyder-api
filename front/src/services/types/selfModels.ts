import type { ChargeTrigger, ImageSpecDimensions, ImageSpecKey, PriceSelector, UsageQuantityKey } from "./rateCards";
import type { BillingScene } from "./models";

export interface SelfModelRow {
  provider_id: number;
  provider_key: string;
  provider_name: string;
  model_id: number;
  model_name: string;
  direct_name: string | null;
  direct_names: string[];
  logical_names: string[];
  billing: "FREE" | "PAID" | "UNKNOWN";
  scenes: Array<{ scene: BillingScene; status: "FREE" | "METERED" | "PRICE_UNAVAILABLE" }>;
}

export interface SelfModelPage {
  items: SelfModelRow[];
  total: number;
  limit: number;
  offset: number;
  providers: Array<{ id: number; key: string; name: string }>;
  access_state_id: string;
}

export interface SelfModelFilters {
  search?: string;
  provider_ids?: string;
  billing?: "FREE" | "PAID";
  only_logical?: boolean;
  limit: number;
  offset: number;
}

export interface SelfPriceItem {
  selector: PriceSelector;
  charge_trigger: ChargeTrigger | null;
  unit: "MILLION_TOKENS" | "ITEM";
  flat_amount_picos: string | null;
  spec_dimensions: ImageSpecDimensions | null;
  spec_rows: Array<{ spec: ImageSpecKey; amount_picos: string }>;
  unmatched_spec_default_amount_picos: string | null;
}

export interface SelfScenePrice {
  scene: BillingScene;
  status: "FREE" | "METERED" | "PRICE_UNAVAILABLE";
  currency: string | null;
  rate_card_version_id: number | null;
  rate_card_effective_from: number | null;
  schedule_version_id: number | null;
  schedule_name: string | null;
  schedule_description: string | null;
  selected_profile: string | null;
  adjustment_factor_permille: number | null;
  valid_until: number | null;
  tier_basis: UsageQuantityKey | null;
  bands: Array<{ min_basis_quantity: string; items: SelfPriceItem[] }>;
  profiles: Array<{ kind: "STANDARD" | "PERIODIC_DEFAULT" | "PERIODIC_ALTERNATE"; tier_basis: UsageQuantityKey | null; bands: SelfScenePrice["bands"] }>;
  calendar: import("@/pages/pricing-schedule/composables/scheduleEditor").SchedulePayload | null;
}

export interface SelfModelPrices {
  model_id: number;
  quoted_at: number;
  access_state_id: string;
  scenes: SelfScenePrice[];
}
