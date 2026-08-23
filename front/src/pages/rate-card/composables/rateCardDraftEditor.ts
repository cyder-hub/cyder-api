import type {
  ChargeTrigger,
  ModelKind,
  PriceBand,
  RateCardConfig,
  RateCardVersionDetail,
  TouWindow,
  UsageMeter,
} from "../../../services/types/index";
import {
  formatMinuteOfDay,
  formatMultiplierPpm,
  formatPicoAmount,
  parseMinuteOfDay,
  parseMultiplierPpm,
  parsePicoAmount,
  parseSafeInteger,
  RateCardNumberError,
} from "./rateCardNumbers.ts";

export const ALL_USAGE_METERS: UsageMeter[] = [
  "token.uncached_input",
  "token.cache_write",
  "token.cache_read",
  "token.output",
  "request.count",
  "image.input_count",
  "image.output_count",
];

export function applicableRateCardMeters(modelKind: ModelKind): UsageMeter[] {
  return modelKind === "CHAT"
    ? [...ALL_USAGE_METERS]
    : ["token.uncached_input", "request.count", "image.input_count"];
}

export interface EditablePriceItem {
  meter: UsageMeter;
  amount: string;
  pricingQuantity: string;
  chargeTrigger: ChargeTrigger | null;
}

export interface EditablePriceBand {
  threshold: string;
  items: EditablePriceItem[];
}

export interface EditableTouWindow {
  weekday: number;
  start: string;
  end: string;
  multiplier: string;
}

export interface EditableRateCardDraft {
  versionId: number;
  versionNumber: number;
  revision: number;
  effectiveFromUtc: string;
  base: EditablePriceBand | null;
  tiers: EditablePriceBand[];
  touWindows: EditableTouWindow[];
}

export interface DraftEditorIssue {
  path: string;
  code: string;
  message: string;
}

export type BuildDraftResult =
  | { ok: true; config: RateCardConfig }
  | { ok: false; issues: DraftEditorIssue[] };

function editableItem(item: PriceBand["items"][number]): EditablePriceItem {
  return {
    meter: item.meter,
    amount: formatPicoAmount(item.amount_picos),
    pricingQuantity: String(item.pricing_quantity),
    chargeTrigger: item.charge_trigger,
  };
}

function editableBand(band: PriceBand): EditablePriceBand {
  return {
    threshold: String(band.min_total_input_tokens),
    items: band.items.map(editableItem),
  };
}

export function hydrateRateCardDraft(
  version: RateCardVersionDetail,
): EditableRateCardDraft {
  return {
    versionId: version.id,
    versionNumber: version.version_number,
    revision: version.revision,
    effectiveFromUtc:
      version.config.effective_from === null
        ? ""
        : new Date(version.config.effective_from).toISOString(),
    base: version.config.base ? editableBand(version.config.base) : null,
    tiers: version.config.tiers.map(editableBand),
    touWindows: version.config.tou_windows.map((window) => ({
      weekday: window.weekday,
      start: formatMinuteOfDay(window.start_minute),
      end: formatMinuteOfDay(window.end_minute, true),
      multiplier: formatMultiplierPpm(window.multiplier_ppm),
    })),
  };
}

export function createEmptyEditableDraft(
  versionId: number,
  versionNumber: number,
  revision: number,
): EditableRateCardDraft {
  return {
    versionId,
    versionNumber,
    revision,
    effectiveFromUtc: "",
    base: null,
    tiers: [],
    touWindows: [],
  };
}

export function createEmptyBand(threshold = "0"): EditablePriceBand {
  return { threshold, items: [] };
}

export function createPriceItem(meter: UsageMeter): EditablePriceItem {
  return {
    meter,
    amount: "0",
    pricingQuantity: "1000000",
    chargeTrigger: meter === "request.count" ? "UPSTREAM_SUCCESS" : null,
  };
}

export function addMeterToBand(
  band: EditablePriceBand,
  meter: UsageMeter,
): boolean {
  if (band.items.some((item) => item.meter === meter)) return false;
  band.items.push(createPriceItem(meter));
  return true;
}

export function cloneNextTier(draft: EditableRateCardDraft): boolean {
  if (!draft.base || draft.tiers.length >= 32) return false;
  const source = draft.tiers.at(-1) ?? draft.base;
  draft.tiers.push({
    threshold: "",
    items: source.items.map((item) => ({ ...item })),
  });
  return true;
}

export function moveTier(
  draft: EditableRateCardDraft,
  index: number,
  direction: -1 | 1,
): boolean {
  const target = index + direction;
  if (index < 0 || index >= draft.tiers.length || target < 0 || target >= draft.tiers.length) {
    return false;
  }
  const [tier] = draft.tiers.splice(index, 1);
  if (!tier) return false;
  draft.tiers.splice(target, 0, tier);
  return true;
}

export function splitCrossMidnightWindow(
  draft: EditableRateCardDraft,
  index: number,
): boolean {
  const window = draft.touWindows[index];
  if (!window) return false;
  let start: number;
  let end: number;
  try {
    start = parseMinuteOfDay(window.start);
    end = parseMinuteOfDay(window.end, true);
  } catch {
    return false;
  }
  if (start <= end || end === 1_440) return false;
  const nextWeekday = window.weekday === 7 ? 1 : window.weekday + 1;
  draft.touWindows.splice(
    index,
    1,
    { ...window, end: "24:00" },
    { ...window, weekday: nextWeekday, start: "00:00" },
  );
  return true;
}

function parseEffectiveFrom(value: string): number | null {
  const normalized = value.trim();
  if (!normalized) return null;
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d{1,3})?)?Z$/.test(normalized)) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Effective time must be an absolute UTC ISO timestamp ending in Z",
    );
  }
  const parsed = Date.parse(normalized);
  if (!Number.isSafeInteger(parsed) || parsed < 0) {
    throw new RateCardNumberError("OUT_OF_RANGE", "Effective time is invalid");
  }
  return parsed;
}

function issue(
  issues: DraftEditorIssue[],
  path: string,
  code: string,
  error: unknown,
): void {
  issues.push({
    path,
    code,
    message: error instanceof Error ? error.message : String(error),
  });
}

function buildBand(
  band: EditablePriceBand,
  path: string,
  modelKind: ModelKind,
  base: boolean,
  issues: DraftEditorIssue[],
): PriceBand | null {
  let threshold = 0;
  try {
    threshold = parseSafeInteger(band.threshold, { min: base ? 0 : 1 });
    if (base && threshold !== 0) {
      throw new RateCardNumberError("OUT_OF_RANGE", "Base threshold must be zero");
    }
  } catch (error) {
    issue(issues, `${path}.min_total_input_tokens`, "invalid_threshold", error);
  }

  const applicable = new Set(applicableRateCardMeters(modelKind));
  const seen = new Set<UsageMeter>();
  const items = band.items.flatMap((item, index) => {
    const itemPath = `${path}.items[${index}]`;
    if (!applicable.has(item.meter)) {
      issue(issues, `${itemPath}.meter`, "meter_not_applicable", "Meter is not applicable");
      return [];
    }
    if (seen.has(item.meter)) {
      issue(issues, `${itemPath}.meter`, "duplicate_meter", "Meter is duplicated");
      return [];
    }
    seen.add(item.meter);
    if (item.meter === "request.count" && !item.chargeTrigger) {
      issue(issues, `${itemPath}.charge_trigger`, "missing_trigger", "Request count requires a trigger");
    }
    if (item.meter !== "request.count" && item.chargeTrigger) {
      issue(issues, `${itemPath}.charge_trigger`, "unexpected_trigger", "Only request count accepts a trigger");
    }
    let amountPicos = 0;
    let pricingQuantity = 0;
    try {
      amountPicos = parsePicoAmount(item.amount);
    } catch (error) {
      issue(issues, `${itemPath}.amount_picos`, "invalid_amount", error);
    }
    try {
      pricingQuantity = parseSafeInteger(item.pricingQuantity, { min: 1 });
    } catch (error) {
      issue(issues, `${itemPath}.pricing_quantity`, "invalid_quantity", error);
    }
    return [
      {
        meter: item.meter,
        amount_picos: amountPicos,
        pricing_quantity: pricingQuantity,
        charge_trigger: item.meter === "request.count" ? item.chargeTrigger : null,
      },
    ];
  });
  return { min_total_input_tokens: threshold, items };
}

export function buildRateCardDraftConfig(
  draft: EditableRateCardDraft,
  modelKind: ModelKind,
  requirePublishable = false,
): BuildDraftResult {
  const issues: DraftEditorIssue[] = [];
  let effectiveFrom: number | null = null;
  try {
    effectiveFrom = parseEffectiveFrom(draft.effectiveFromUtc);
  } catch (error) {
    issue(issues, "effective_from", "invalid_utc_timestamp", error);
  }
  if (draft.tiers.length > 32) {
    issue(issues, "tiers", "too_many_tiers", "At most 32 tiers are allowed");
  }
  if (draft.touWindows.length > 64) {
    issue(issues, "tou_windows", "too_many_windows", "At most 64 TOU windows are allowed");
  }
  if (!draft.base && (requirePublishable || draft.tiers.length)) {
    issue(issues, "base", "missing_base", "A Base band is required");
  }
  const base = draft.base
    ? buildBand(draft.base, "base", modelKind, true, issues)
    : null;
  const tiers = draft.tiers.map((tier, index) =>
    buildBand(tier, `tiers[${index}]`, modelKind, false, issues),
  );
  let previousThreshold = 0;
  for (const [index, tier] of tiers.entries()) {
    if (tier && tier.min_total_input_tokens <= previousThreshold) {
      issue(
        issues,
        `tiers[${index}].min_total_input_tokens`,
        "tier_not_increasing",
        "Tier thresholds must be strictly increasing in displayed order",
      );
    }
    if (tier) previousThreshold = tier.min_total_input_tokens;
  }
  if (base) {
    const signature = (band: PriceBand) =>
      band.items
        .map((item) => `${item.meter}:${item.charge_trigger ?? "NONE"}`)
        .sort()
        .join("|");
    for (const [index, tier] of tiers.entries()) {
      if (tier && signature(tier) !== signature(base)) {
        issue(
          issues,
          `tiers[${index}].items`,
          "tier_parity",
          "Every tier must contain the same Meter and request trigger set as Base",
        );
      }
    }
    if (requirePublishable && base.items.length === 0) {
      issue(issues, "base.items", "missing_price", "Publish requires at least one Price Item");
    }
  }

  const touWindows: TouWindow[] = draft.touWindows.flatMap((window, index) => {
    const path = `tou_windows[${index}]`;
    let start = 0;
    let end = 0;
    let multiplier = 0;
    try {
      start = parseMinuteOfDay(window.start);
      end = parseMinuteOfDay(window.end, true);
      if (start >= end) {
        throw new RateCardNumberError(
          "OUT_OF_RANGE",
          "Cross-midnight windows must be explicitly split before save",
        );
      }
    } catch (error) {
      issue(issues, `${path}.start_minute`, "invalid_tou_range", error);
    }
    try {
      multiplier = parseMultiplierPpm(window.multiplier);
    } catch (error) {
      issue(issues, `${path}.multiplier_ppm`, "invalid_multiplier", error);
    }
    if (!Number.isSafeInteger(window.weekday) || window.weekday < 1 || window.weekday > 7) {
      issue(issues, `${path}.weekday`, "invalid_weekday", "Weekday must be between 1 and 7");
    }
    return [{ weekday: window.weekday, start_minute: start, end_minute: end, multiplier_ppm: multiplier }];
  });
  const byWeekday = new Map<number, TouWindow[]>();
  touWindows.forEach((window) => {
    const values = byWeekday.get(window.weekday) ?? [];
    values.push(window);
    byWeekday.set(window.weekday, values);
  });
  for (const [weekday, windows] of byWeekday) {
    windows.sort((left, right) => left.start_minute - right.start_minute);
    for (let index = 1; index < windows.length; index += 1) {
      if ((windows[index - 1]?.end_minute ?? 0) > (windows[index]?.start_minute ?? 0)) {
        issue(
          issues,
          `tou_windows.weekday.${weekday}`,
          "tou_overlap",
          "TOU windows cannot overlap on the same UTC weekday",
        );
      }
    }
  }

  if (issues.length) return { ok: false, issues };
  return {
    ok: true,
    config: {
      effective_from: effectiveFrom,
      base,
      tiers: tiers.filter((tier): tier is PriceBand => tier !== null),
      tou_windows: touWindows,
    },
  };
}
