import { request } from "./http";
import type { BillingScene, ImageSpecKey, PriceSelector, PricingPayloadV4, RateCardVersionDetail, UsageQuantityKey } from "./types";

export interface SimulationUsage {
  quantities: { key: UsageQuantityKey; value: { state: "KNOWN"; quantity: string } | { state: "UNKNOWN" } }[];
  images: (ImageSpecKey | null)[];
}
export interface PriceSimulationContext {
  kind: "MODEL_BINDING" | "DRAFT";
  model_id: number | null;
  model_revision: number | null;
  profile_revision: number | null;
  pricing_generation: number;
  accounting_generation: number | null;
  rate_card_id: number | null;
  rate_card_version_id: number | null;
  rate_card_schema_version: number | null;
  pricing_digest: string | null;
  selected_profile: "STANDARD" | "PERIODIC_DEFAULT" | "PERIODIC_ALTERNATE" | null;
  schedule: { schedule_id: number; version_id: number; effective_from: number; pricing_at: number; digest: string; matched: boolean; reason: "EXCLUDED_DATE" | "INCLUDED_DATE" | "BASE_RULE" | "NO_MATCH" } | null;
  valid_until: number | null;
}
export interface PriceSimulationResponse {
  scene: BillingScene;
  pricing_at: number;
  context: PriceSimulationContext;
  currency: string | null;
  coverage: "COMPLETE" | "PARTIAL" | "UNKNOWN" | "FAILED";
  unavailable_reason: "MISSING_BINDING" | "MISSING_EFFECTIVE_RATE_CARD_VERSION" | "INVALID_PRICE" | "SCENE_MISMATCH" | "SCHEDULE_UNAVAILABLE" | "MISSING_EFFECTIVE_SCHEDULE_VERSION" | null;
  tier_basis_quantity: string | null;
  selected_tier_min_quantity: string | null;
  subtotal_before_adjustment_picos: string | null;
  adjustment_factor_ppm: number | null;
  subtotal_after_adjustment_picos: string | null;
  lines: { ordinal: number; selector: PriceSelector; quantity: string; unit_amount_picos: string; pricing_quantity: string; amount_picos: string; price_source: "FLAT" | "SPEC_ROW" | "UNMATCHED_SPEC_DEFAULT" }[];
  issues: { code: "MISSING_USAGE" | "MISSING_PRICE" | "UNKNOWN_SPEC" | "UNMATCHED_SPEC" | "TIER_BASIS_UNKNOWN" | "IMAGE_QUANTITY_CONFLICT" | "OVERFLOW"; selector: PriceSelector | null }[];
}
export type PriceSimulationTarget =
  | { kind: "MODEL_BINDING"; scene: BillingScene; modelId: number; modelRevision: number; profileRevision: number; versions: RateCardVersionDetail[] }
  | { kind: "DRAFT"; scene: BillingScene; currency: string; scheduleId: number | null; pricing: PricingPayloadV4 | null };

export function simulatePrice(target: PriceSimulationTarget, pricingAt: number, usage: SimulationUsage, signal?: AbortSignal): Promise<PriceSimulationResponse> {
  if (target.kind === "MODEL_BINDING") {
    return request.post(`/api/admin/model/${target.modelId}/price-simulation`, {
      expected_model_revision: target.modelRevision, expected_profile_revision: target.profileRevision,
      scene: target.scene, pricing_at: pricingAt, usage,
    }, { signal });
  }
  return request.post("/api/admin/rate-card/price-simulation", {
    scene: target.scene, currency: target.currency, pricing_at: pricingAt, pricing_payload: target.pricing, schedule_id: target.scheduleId, usage,
  }, { signal });
}
