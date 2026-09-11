import type {
  ChargeTrigger,
  DaySelector,
  ModelKind,
  PriceBand,
  PriceItem,
  PriceProfile,
  PricingPayload,
  RateCardVersionDetail,
  ScheduleWindow,
  UsageMeter,
} from "../../../services/types/index";
import {
  formatMinuteOfDay,
  formatPicoAmount,
  parseMinuteOfDay,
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
    : ["token.uncached_input", "request.count"];
}

export type PricingMode = "STANDARD" | "SCHEDULED";
export type DaySelectorKind = DaySelector["kind"];

export interface EditablePriceItem {
  meter: UsageMeter;
  primaryAmount: string;
  alternateAmount: string;
  pricingQuantity: string;
  chargeTrigger: ChargeTrigger | null;
}

export interface EditablePriceBand {
  threshold: string;
  items: EditablePriceItem[];
}

export interface EditableScheduleWindow {
  selectorKind: DaySelectorKind;
  weekdays: number[];
  start: string;
  end: string;
}

export interface PricingProfileEditorState {
  effectiveFromUtc: string;
  mode: PricingMode;
  timezone: string;
  base: EditablePriceBand;
  tiers: EditablePriceBand[];
  windows: EditableScheduleWindow[];
}

export interface PricingEditorIssue {
  path: string;
  code: string;
  message: string;
}

export type BuildPricingResult =
  | { ok: true; effectiveFrom: number; pricing: PricingPayload }
  | { ok: false; issues: PricingEditorIssue[] };

export function createPriceItem(meter: UsageMeter): EditablePriceItem {
  return {
    meter,
    primaryAmount: "",
    alternateAmount: "",
    pricingQuantity: meter.startsWith("token.") ? "1000000" : "1",
    chargeTrigger: meter === "request.count" ? "UPSTREAM_SUCCESS" : null,
  };
}

export function createEmptyPricingEditor(modelKind: ModelKind): PricingProfileEditorState {
  return {
    effectiveFromUtc: new Date(Date.now() + 5 * 60_000).toISOString(),
    mode: "STANDARD",
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
    base: {
      threshold: "0",
      items: applicableRateCardMeters(modelKind).map(createPriceItem),
    },
    tiers: [],
    windows: [],
  };
}

function editableItem(primary: PriceItem, alternate?: PriceItem): EditablePriceItem {
  return {
    meter: primary.meter,
    primaryAmount: formatPicoAmount(primary.amount_picos),
    alternateAmount: formatPicoAmount(alternate?.amount_picos ?? primary.amount_picos),
    pricingQuantity: String(primary.pricing_quantity),
    chargeTrigger: primary.charge_trigger,
  };
}

function editableBand(primary: PriceBand, alternate?: PriceBand): EditablePriceBand {
  return {
    threshold: String(primary.min_total_input_tokens),
    items: primary.items.map((item, index) => editableItem(item, alternate?.items[index])),
  };
}

export function hydratePricingEditor(version: RateCardVersionDetail): PricingProfileEditorState {
  const scheduled = version.pricing.scheduled;
  const primary = version.pricing.standard ?? scheduled?.default_profile;
  if (!primary) throw new Error("Pricing Version has no profile");
  const alternate = scheduled?.alternate_profile;
  return {
    effectiveFromUtc: new Date(version.effective_from).toISOString(),
    mode: scheduled ? "SCHEDULED" : "STANDARD",
    timezone: scheduled?.timezone ?? "UTC",
    base: editableBand(primary.base, alternate?.base),
    tiers: primary.tiers.map((band, index) => editableBand(band, alternate?.tiers[index])),
    windows: (scheduled?.windows ?? []).map((window) => ({
      selectorKind: window.day_selector.kind,
      weekdays:
        window.day_selector.kind === "EXPLICIT_DAYS"
          ? [...window.day_selector.weekdays]
          : [],
      start: formatMinuteOfDay(window.start_minute),
      end: formatMinuteOfDay(window.end_minute, true),
    })),
  };
}

export function addTier(state: PricingProfileEditorState): boolean {
  if (state.tiers.length >= 5) return false;
  const source = state.tiers.at(-1) ?? state.base;
  state.tiers.push({
    threshold: "",
    items: source.items.map((item) => ({ ...item })),
  });
  return true;
}

export function addMeter(band: EditablePriceBand, meter: UsageMeter): boolean {
  if (band.items.some((item) => item.meter === meter)) return false;
  band.items.push(createPriceItem(meter));
  return true;
}

export function splitCrossMidnightWindow(
  state: PricingProfileEditorState,
  index: number,
): boolean {
  const window = state.windows[index];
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
  const days =
    window.selectorKind === "EVERY_DAY"
      ? [1, 2, 3, 4, 5, 6, 7]
      : window.selectorKind === "WEEKDAYS"
        ? [1, 2, 3, 4, 5]
        : window.selectorKind === "WEEKENDS"
          ? [6, 7]
          : window.weekdays;
  const nextDays = [...new Set(days.map((day) => (day === 7 ? 1 : day + 1)))].sort(
    (left, right) => left - right,
  );
  state.windows.splice(
    index,
    1,
    { ...window, selectorKind: "EXPLICIT_DAYS", weekdays: [...days], end: "24:00" },
    { ...window, selectorKind: "EXPLICIT_DAYS", weekdays: nextDays, start: "00:00" },
  );
  return true;
}

function pushIssue(
  issues: PricingEditorIssue[],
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

function parseEffectiveFrom(value: string, now: number): number {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d{1,3})?)?Z$/.test(value.trim())) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Effective time must be an absolute UTC ISO timestamp ending in Z",
    );
  }
  const parsed = Date.parse(value);
  if (!Number.isSafeInteger(parsed) || parsed < now) {
    throw new RateCardNumberError("OUT_OF_RANGE", "Effective time cannot be in the past");
  }
  return parsed;
}

function buildBand(
  editable: EditablePriceBand,
  modelKind: ModelKind,
  path: string,
  isBase: boolean,
  issues: PricingEditorIssue[],
): { primary: PriceBand; alternate: PriceBand } {
  let threshold = 0;
  try {
    threshold = parseSafeInteger(editable.threshold, { min: isBase ? 0 : 1 });
    if (isBase && threshold !== 0) throw new Error("Base threshold must be zero");
  } catch (error) {
    pushIssue(issues, `${path}.min_total_input_tokens`, "invalid_threshold", error);
  }
  const allowed = new Set(applicableRateCardMeters(modelKind));
  const seen = new Set<UsageMeter>();
  const primary: PriceItem[] = [];
  const alternate: PriceItem[] = [];
  for (const [index, item] of editable.items.entries()) {
    const itemPath = `${path}.items[${index}]`;
    if (!allowed.has(item.meter) || seen.has(item.meter)) {
      pushIssue(issues, `${itemPath}.meter`, "invalid_meter", "Meter is invalid or duplicated");
      continue;
    }
    seen.add(item.meter);
    if (!item.primaryAmount.trim()) {
      if (item.alternateAmount.trim()) {
        pushIssue(
          issues,
          `${itemPath}.amount_picos`,
          "missing_primary_amount",
          "Enter the standard price before an alternate-period price",
        );
      }
      continue;
    }
    if ((item.meter === "request.count") !== Boolean(item.chargeTrigger)) {
      pushIssue(issues, `${itemPath}.charge_trigger`, "invalid_trigger", "Charge trigger shape is invalid");
    }
    try {
      const pricingQuantity = parseSafeInteger(item.pricingQuantity, { min: 1 });
      const common = {
        meter: item.meter,
        pricing_quantity: pricingQuantity,
        charge_trigger: item.chargeTrigger,
      };
      primary.push({ ...common, amount_picos: parsePicoAmount(item.primaryAmount) });
      alternate.push({ ...common, amount_picos: parsePicoAmount(item.alternateAmount.trim() || item.primaryAmount) });
    } catch (error) {
      pushIssue(issues, itemPath, "invalid_number", error);
    }
  }
  if (!primary.length) pushIssue(issues, `${path}.items`, "empty", "At least one price item is required");
  return {
    primary: { min_total_input_tokens: threshold, items: primary },
    alternate: { min_total_input_tokens: threshold, items: alternate },
  };
}

function buildSelector(window: EditableScheduleWindow): DaySelector {
  if (window.selectorKind !== "EXPLICIT_DAYS") return { kind: window.selectorKind };
  const weekdays = [...new Set(window.weekdays)].sort((left, right) => left - right);
  if (!weekdays.length || weekdays.some((day) => day < 1 || day > 7)) {
    throw new Error("Explicit weekdays must contain unique values from 1 through 7");
  }
  return { kind: "EXPLICIT_DAYS", weekdays };
}

function buildWindows(
  editable: EditableScheduleWindow[],
  issues: PricingEditorIssue[],
): ScheduleWindow[] {
  if (!editable.length || editable.length > 64) {
    pushIssue(issues, "scheduled.windows", "count", "Scheduled pricing requires 1 to 64 windows");
  }
  const expanded = new Set<string>();
  return editable.flatMap((window, index) => {
    try {
      const start = parseMinuteOfDay(window.start);
      const end = parseMinuteOfDay(window.end, true);
      if (start >= end) throw new Error("Cross-midnight windows must be split into two rows");
      const selector = buildSelector(window);
      const days =
        selector.kind === "EVERY_DAY"
          ? [1, 2, 3, 4, 5, 6, 7]
          : selector.kind === "WEEKDAYS"
            ? [1, 2, 3, 4, 5]
            : selector.kind === "WEEKENDS"
              ? [6, 7]
              : selector.weekdays;
      for (const day of days) {
        for (let minute = start; minute < end; minute += 1) {
          const key = `${day}:${minute}`;
          if (expanded.has(key)) throw new Error("Schedule windows overlap");
          expanded.add(key);
        }
      }
      return [{ day_selector: selector, start_minute: start, end_minute: end }];
    } catch (error) {
      pushIssue(issues, `scheduled.windows[${index}]`, "invalid_window", error);
      return [];
    }
  });
}

export function buildPricingPayload(
  state: PricingProfileEditorState,
  modelKind: ModelKind,
  now = Date.now(),
): BuildPricingResult {
  const issues: PricingEditorIssue[] = [];
  let effectiveFrom = now;
  try {
    effectiveFrom = parseEffectiveFrom(state.effectiveFromUtc, now);
  } catch (error) {
    pushIssue(issues, "effective_from", "invalid_time", error);
  }

  const base = buildBand(state.base, modelKind, "base", true, issues);
  const tiers = state.tiers.map((tier, index) =>
    buildBand(tier, modelKind, `tiers[${index}]`, false, issues),
  );
  let previous = 0;
  for (const [index, tier] of tiers.entries()) {
    if (tier.primary.min_total_input_tokens <= previous) {
      pushIssue(issues, `tiers[${index}].min_total_input_tokens`, "order", "Tier thresholds must increase");
    }
    previous = tier.primary.min_total_input_tokens;
    const baseShape = base.primary.items.map((item) => [item.meter, item.pricing_quantity, item.charge_trigger]);
    const tierShape = tier.primary.items.map((item) => [item.meter, item.pricing_quantity, item.charge_trigger]);
    if (JSON.stringify(baseShape) !== JSON.stringify(tierShape)) {
      pushIssue(issues, `tiers[${index}].items`, "shape", "Every band must use the same price-item structure");
    }
  }

  const primaryProfile: PriceProfile = {
    base: base.primary,
    tiers: tiers.map((tier) => tier.primary),
  };
  const alternateProfile: PriceProfile = {
    base: base.alternate,
    tiers: tiers.map((tier) => tier.alternate),
  };

  let pricing: PricingPayload;
  if (state.mode === "STANDARD") {
    pricing = { standard: primaryProfile, scheduled: null };
  } else {
    try {
      new Intl.DateTimeFormat("en", { timeZone: state.timezone }).format(0);
    } catch (error) {
      pushIssue(issues, "scheduled.timezone", "iana_timezone", error);
    }
    pricing = {
      standard: null,
      scheduled: {
        default_profile: primaryProfile,
        alternate_profile: alternateProfile,
        timezone: state.timezone,
        windows: buildWindows(state.windows, issues),
      },
    };
  }
  return issues.length ? { ok: false, issues } : { ok: true, effectiveFrom, pricing };
}
