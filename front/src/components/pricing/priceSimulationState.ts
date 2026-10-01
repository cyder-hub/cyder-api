import type { BillingScene, ImageSpecKey, PriceSelector, PricingPayload, PricingPayloadV3, RateCardVersionDetail, SpecLabel } from "../../services/types/index";
import type { PriceSimulationTarget, SimulationUsage } from "../../services/priceSimulation";
import { selectorId, selectorOptionsForScene, type PriceSelectorId } from "../../pages/rate-card/composables/pricingProfileEditor.ts";

export type SimulationPreset = "short" | "daily" | "long" | "cacheRead" | "cacheWrite" | "oneImage" | "fourImages" | "inputSmall" | "inputLarge";
export interface QuantityDraft { id: PriceSelectorId; quantity: string; unknown: boolean }
export interface ImageDraft { width: string; height: string; resolution: string; quality: string; unknown: boolean }
export interface UsageDraft { quantities: QuantityDraft[]; images: ImageDraft[] }
export const I64_MAX = 9_223_372_036_854_775_807n;

export function quantityOptions(scene: BillingScene) {
  return selectorOptionsForScene(scene).filter(option => option.selector.kind === "USAGE" && option.id !== "token_input_aggregate");
}
export function presetsForScene(scene: BillingScene): SimulationPreset[] {
  if (scene === "CONVERSATION") return ["short", "daily", "long", "cacheRead", "cacheWrite", "oneImage", "fourImages"];
  if (["EMBEDDING", "RERANK", "COUNT_TOKENS"].includes(scene)) return ["inputSmall", "inputLarge"];
  return ["oneImage", "fourImages"];
}
export function emptyUsageDraft(scene: BillingScene): UsageDraft {
  return { quantities: quantityOptions(scene).map(option => ({ id: option.id, quantity: "0", unknown: false })), images: [] };
}
export function applyPreset(scene: BillingScene, preset: SimulationPreset, size = "1024x1024"): UsageDraft {
  if (!presetsForScene(scene).includes(preset)) throw new Error("preset does not apply to scene");
  const draft = emptyUsageDraft(scene);
  const set = (id: PriceSelectorId, value: string) => { const quantity = draft.quantities.find(value => value.id === id); if (quantity) quantity.quantity = value; };
  const text: Partial<Record<SimulationPreset, [string, string]>> = { short: ["1000", "500"], daily: ["8000", "2000"], long: ["64000", "4000"], cacheRead: ["1000", "1000"], cacheWrite: ["1000", "1000"], inputSmall: ["1000", "0"], inputLarge: ["8000", "0"] };
  const values = text[preset];
  if (values) { set("token_input_uncached", values[0]); set("token_output", values[1]); }
  if (preset === "cacheRead") set("token_input_cache_read", "7000");
  if (preset === "cacheWrite") set("token_input_cache_write", "7000");
  if (preset === "oneImage" || preset === "fourImages") {
    if (!["1024x1024", "1024x1536", "1536x1024"].includes(size)) throw new Error("invalid preset size");
    const count = preset === "oneImage" ? 1 : 4;
    set("image_final", String(count));
    const [width, height] = size.split("x");
    draft.images = Array.from({ length: count }, () => ({ width: width!, height: height!, resolution: "", quality: "", unknown: false }));
  }
  return draft;
}
export function isValidQuantity(value: string): boolean { return /^\d{1,19}$/.test(value) && BigInt(value) <= I64_MAX; }
export function totalInputQuantity(draft: UsageDraft): string | null {
  const inputs = draft.quantities.filter(value => ["token_input_uncached", "token_input_cache_read", "token_input_cache_write"].includes(value.id));
  if (inputs.some(value => value.unknown || !isValidQuantity(value.quantity))) return null;
  const total = inputs.reduce((sum, value) => sum + BigInt(value.quantity), 0n);
  return total <= I64_MAX ? total.toString() : null;
}
export function labelToken(value: SpecLabel): string { return JSON.stringify(value); }
export function simulationPricingAt(target: PriceSimulationTarget | null, pricingAt: number): PricingPayload | PricingPayloadV3 | null {
  if (!target) return null;
  if (target.kind === "DRAFT") return target.pricing;
  if (!Number.isFinite(pricingAt) || pricingAt < 0) return null;
  const effective = target.versions.reduce<RateCardVersionDetail | null>((selected, version) => {
    if (version.cancelled_at !== null || version.effective_from > pricingAt) return selected;
    return !selected || version.effective_from > selected.effective_from ||
      (version.effective_from === selected.effective_from && version.id > selected.id)
      ? version : selected;
  }, null);
  return effective?.pricing ?? null;
}
export function specLabels(pricing: PricingPayload | PricingPayloadV3 | null, field: "resolution_tier" | "quality"): SpecLabel[] {
  if (!pricing) return [];
  const profiles = pricing.standard ? [pricing.standard] : pricing.scheduled ? [pricing.scheduled.default_profile, pricing.scheduled.alternate_profile] : [];
  const labels = new Map<string, SpecLabel>();
  for (const profile of profiles) for (const band of [profile.base, ...profile.tiers]) for (const item of band.items) {
    if (item.unit_price.mode !== "SPEC_TABLE") continue;
    for (const row of item.unit_price.rows) { const label = row.spec[field]; if (label) labels.set(labelToken(label), label); }
  }
  return [...labels.values()];
}

export type UsageBuildResult = { ok: true; usage: SimulationUsage } | { ok: false; error: "invalidQuantity" | "invalidImage" | "tooMany" | "invalidSelector" };
export function buildSimulationUsage(scene: BillingScene, draft: UsageDraft, pricing: PricingPayload | PricingPayloadV3 | null): UsageBuildResult {
  if (draft.quantities.length > 32 || draft.images.length > 32) return { ok: false, error: "tooMany" };
  const quantities: SimulationUsage["quantities"] = [];
  const seen = new Set<string>();
  for (const value of draft.quantities) {
    const option = quantityOptions(scene).find(option => option.id === value.id);
    if (!option || option.selector.kind !== "USAGE" || seen.has(value.id)) return { ok: false, error: "invalidSelector" };
    seen.add(value.id);
    if (!value.unknown && !isValidQuantity(value.quantity)) return { ok: false, error: "invalidQuantity" };
    quantities.push({ key: option.selector.key, value: value.unknown ? { state: "UNKNOWN" } : { state: "KNOWN", quantity: value.quantity } });
  }
  const label = (token: string, field: "resolution_tier" | "quality") => specLabels(pricing, field).find(value => labelToken(value) === token) ?? null;
  const images: SimulationUsage["images"] = [];
  for (const value of draft.images) {
    if (value.unknown) { images.push(null); continue; }
    if (Boolean(value.width) !== Boolean(value.height) || [value.width, value.height].some(value => value && (!/^\d{1,10}$/.test(value) || BigInt(value) < 1n || BigInt(value) > 4_294_967_295n))) return { ok: false, error: "invalidImage" };
    const spec: ImageSpecKey = { width: value.width ? Number(value.width) : null, height: value.height ? Number(value.height) : null, resolution_tier: label(value.resolution, "resolution_tier"), quality: label(value.quality, "quality") };
    if ((value.resolution && !spec.resolution_tier) || (value.quality && !spec.quality)) return { ok: false, error: "invalidImage" };
    images.push(spec);
  }
  return { ok: true, usage: { quantities, images } };
}
export function simulationSignature(target: PriceSimulationTarget | null, draft: UsageDraft, localTime: string): string { return JSON.stringify([target, draft, localTime]); }
export interface SimulationTicket { serial: number; signature: string }
export function canAcceptSimulation(currentSerial: number, currentSignature: string, open: boolean, ticket: SimulationTicket): boolean { return open && currentSerial === ticket.serial && currentSignature === ticket.signature; }
export function selectorLabelId(selector: PriceSelector): PriceSelectorId | null {
  return selectorId(selector) || null;
}
