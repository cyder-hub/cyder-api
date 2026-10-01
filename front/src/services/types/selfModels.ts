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
  access_revision: number;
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
  pricing_quantity: number;
  unit: "PRICED_QUANTITY";
  flat_amount: string | null;
  spec_dimensions: ImageSpecDimensions | null;
  spec_rows: Array<{ spec: ImageSpecKey; amount: string }>;
  unmatched_spec_default_amount: string | null;
}

export interface SelfScenePrice {
  scene: BillingScene;
  status: "FREE" | "METERED" | "PRICE_UNAVAILABLE";
  currency: string | null;
  rate_card_version_id: number | null;
  rate_card_effective_from: number | null;
  schedule_version_id: number | null;
  selected_profile: string | null;
  adjustment_factor_ppm: number | null;
  valid_until: number | null;
  tier_basis: UsageQuantityKey | null;
  bands: Array<{ min_basis_quantity: number; items: SelfPriceItem[] }>;
}

export interface SelfModelPrices {
  model_id: number;
  quoted_at: number;
  access_revision: number;
  scenes: SelfScenePrice[];
}
