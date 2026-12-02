import type { BillingScene, PriceProfile, PricingPayload, RateCardVersionDetail } from "@/services/types";
import {
  buildProfile, createPriceItem, editableBand, initialSelectorIds, parseEffectiveFrom,
  addTier, TOTAL_INPUT_TOKENS_TIER_BASIS,
  type EditablePriceBand, type PricingEditorIssue, type PricingMode,
} from "./pricingProfileEditor.ts";

export interface PricingEditorState {
  effectiveFromUtc: string;
  mode: PricingMode;
  scheduleId: number | null;
  tierMode: PriceProfile["tier_mode"];
  base: EditablePriceBand;
  tiers: EditablePriceBand[];
}

export function createEmptyPricingEditor(scene: BillingScene): PricingEditorState {
  return {
    effectiveFromUtc: new Date(Date.now() + 5 * 60_000).toISOString(),
    mode: "STANDARD", scheduleId: null, tierMode: "NONE",
    base: { threshold: "0", items: initialSelectorIds(scene).map(createPriceItem) }, tiers: [],
  };
}

export type BuildPricingStructureResult =
  | { ok: true; pricing: PricingPayload }
  | { ok: false; issues: PricingEditorIssue[] };
export type BuildPricingResult =
  | { ok: true; effectiveFrom: number; scheduleId: number | null; pricing: PricingPayload }
  | { ok: false; issues: PricingEditorIssue[] };

function profileFields(state: PricingEditorState) {
  return { mode: state.mode, base: state.base, tiers: state.tiers,
    tierBasis: state.tierMode === "INPUT_TOTAL_TOKENS" ? { ...TOTAL_INPUT_TOKENS_TIER_BASIS } : null };
}

export function addPricingTier(state: PricingEditorState): boolean {
  if (!addTier(profileFields(state))) return false;
  state.tierMode = "INPUT_TOTAL_TOKENS";
  return true;
}

/** Preview and simulation share the exact Current structure without a clock requirement. */
export function buildPricingStructure(state: PricingEditorState, scene: BillingScene): BuildPricingStructureResult {
  const issues: PricingEditorIssue[] = [];
  if (!["NONE", "INPUT_TOTAL_TOKENS"].includes(state.tierMode)) {
    issues.push({ path: "tier_mode", code: "invalid_tier_basis", message: "Tiering requires total input tokens" });
  }
  const profile = (alternate: boolean): PriceProfile => {
    const built = buildProfile(profileFields(state), scene, alternate, issues);
    return { tier_mode: built.tier_basis ? "INPUT_TOTAL_TOKENS" : "NONE", base: built.base, tiers: built.tiers };
  };
  const primary = profile(false);
  let pricing: PricingPayload;
  if (state.mode === "STANDARD") pricing = { standard: primary, scheduled: null };
  else {
    if (state.mode !== "SCHEDULED") issues.push({ path: "mode", code: "invalid_mode", message: "Select a supported pricing mode" });
    if (!Number.isSafeInteger(state.scheduleId) || !state.scheduleId || state.scheduleId <= 0) {
      issues.push({ path: "scheduled.schedule_id", code: "schedule_required", message: "Select a shared Pricing Schedule for scheduled prices" });
    }
    pricing = { standard: null, scheduled: { default_profile: primary, alternate_profile: profile(true) } };
  }
  return issues.length ? { ok: false, issues } : { ok: true, pricing };
}

export function buildPricingPayload(state: PricingEditorState, scene: BillingScene, now = Date.now()): BuildPricingResult {
  const structure = buildPricingStructure(state, scene);
  const issues = structure.ok ? [] : [...structure.issues];
  let effectiveFrom = now;
  try { effectiveFrom = parseEffectiveFrom(state.effectiveFromUtc, now); }
  catch (error) { issues.unshift({ path: "effective_from", code: "invalid_time", message: error instanceof Error ? error.message : String(error) }); }
  return issues.length || !structure.ok ? { ok: false, issues } : {
    ok: true, effectiveFrom, scheduleId: state.mode === "SCHEDULED" ? state.scheduleId : null, pricing: structure.pricing,
  };
}

export function hydratePricingEditor(version: RateCardVersionDetail): PricingEditorState {
  const scheduled = version.pricing.scheduled;
  const primary = version.pricing.standard ?? scheduled?.default_profile;
  if (!primary || !["NONE", "INPUT_TOTAL_TOKENS"].includes(primary.tier_mode)) throw new Error("Pricing Version has no supported price profile");
  const alternate = scheduled?.alternate_profile;
  return {
    effectiveFromUtc: new Date(Math.max(Date.now() + 5 * 60_000, version.effective_from)).toISOString(),
    mode: scheduled ? "SCHEDULED" : "STANDARD", scheduleId: version.schedule_id,
    tierMode: primary.tier_mode,
    base: editableBand(primary.base, alternate?.base),
    tiers: primary.tiers.map((band, index) => editableBand(band, alternate?.tiers[index])),
  };
}
