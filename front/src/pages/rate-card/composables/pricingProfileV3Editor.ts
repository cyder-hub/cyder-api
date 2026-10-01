import type { BillingScene, PriceProfile, PricingPayloadV3, RateCardVersionDetail, UsageQuantityKey } from "@/services/types";
import {
  buildProfile, createPriceItem, editableBand, initialSelectorIds, parseEffectiveFrom,
  type EditablePriceBand, type PricingEditorIssue, type PricingMode,
} from "./pricingProfileEditor.ts";

export interface PricingProfileV3EditorState {
  effectiveFromUtc: string;
  mode: PricingMode;
  scheduleId: number | null;
  migratedFromLegacySchedule: boolean;
  tierBasis: UsageQuantityKey | null;
  base: EditablePriceBand;
  tiers: EditablePriceBand[];
}

export type BuildPricingV3Result =
  | { ok: true; effectiveFrom: number; pricing: PricingPayloadV3 }
  | { ok: false; issues: PricingEditorIssue[] };

export function createEmptyPricingV3Editor(scene: BillingScene): PricingProfileV3EditorState {
  return {
    effectiveFromUtc: new Date(Date.now() + 5 * 60_000).toISOString(),
    mode: "STANDARD",
    scheduleId: null,
    migratedFromLegacySchedule: false,
    tierBasis: null,
    base: { threshold: "0", items: initialSelectorIds(scene).map(createPriceItem) },
    tiers: [],
  };
}

export type BuildPricingV3StructureResult =
  | { ok: true; pricing: PricingPayloadV3 }
  | { ok: false; issues: PricingEditorIssue[] };

export function buildPricingV3Structure(state: PricingProfileV3EditorState, scene: BillingScene): BuildPricingV3StructureResult {
  const issues: PricingEditorIssue[] = [];
  const primary: PriceProfile = buildProfile(state, scene, false, issues);
  let pricing: PricingPayloadV3;
  if (state.mode === "STANDARD") {
    pricing = { standard: primary, scheduled: null };
  } else {
    if (!Number.isSafeInteger(state.scheduleId) || !state.scheduleId || state.scheduleId <= 0) {
      issues.push({ path: "scheduled.schedule_id", code: "schedule_required", message: "Select a shared Pricing Schedule for scheduled prices" });
    }
    pricing = {
      standard: null,
      scheduled: {
        default_profile: primary,
        alternate_profile: buildProfile(state, scene, true, issues),
        schedule_id: state.scheduleId ?? 0,
      },
    };
  }
  return issues.length ? { ok: false, issues } : { ok: true, pricing };
}

export function buildPricingV3Payload(state: PricingProfileV3EditorState, scene: BillingScene, now = Date.now()): BuildPricingV3Result {
  const structure = buildPricingV3Structure(state, scene);
  const issues: PricingEditorIssue[] = structure.ok ? [] : [...structure.issues];
  let effectiveFrom = now;
  try { effectiveFrom = parseEffectiveFrom(state.effectiveFromUtc, now); }
  catch (error) { issues.unshift({ path: "effective_from", code: "invalid_time", message: error instanceof Error ? error.message : String(error) }); }
  return issues.length || !structure.ok ? { ok: false, issues } : { ok: true, effectiveFrom, pricing: structure.pricing };
}

export function hydratePricingV3Editor(version: RateCardVersionDetail): PricingProfileV3EditorState {
  const scheduled = version.pricing.scheduled;
  const primary = version.pricing.standard ?? scheduled?.default_profile;
  if (!primary) throw new Error("Pricing Version has no price profile");
  const alternate = scheduled?.alternate_profile;
  return {
    effectiveFromUtc: new Date(Math.max(Date.now() + 5 * 60_000, version.effective_from)).toISOString(),
    mode: scheduled ? "SCHEDULED" : "STANDARD",
    scheduleId: version.pricing_schema_version === 3 ? version.pricing.scheduled?.schedule_id ?? null : null,
    migratedFromLegacySchedule: version.pricing_schema_version === 2 && scheduled !== null,
    tierBasis: primary.tier_basis ? { ...primary.tier_basis } : null,
    base: editableBand(primary.base, alternate?.base),
    tiers: primary.tiers.map((band, index) => editableBand(band, alternate?.tiers[index])),
  };
}
