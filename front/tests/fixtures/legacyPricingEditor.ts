// Frozen frontend V2 golden helpers. Current pages only import the V4 editor.
import type { BillingScene, PriceProfile } from "../../src/services/types/index.ts";
import { formatMinuteOfDay, parseMinuteOfDay } from "../../src/pages/rate-card/composables/rateCardNumbers.ts";
import { buildProfile, createPriceItem, initialSelectorIds, parseEffectiveFrom, editableBand, type EditableProfileFields, type PricingEditorIssue } from "../../src/pages/rate-card/composables/pricingProfileEditor.ts";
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

export type LegacyRateCardVersionDetail =
  | (RateCardVersionBase & { pricing_schema_version: 2; pricing: PricingPayload })
  | (RateCardVersionBase & { pricing_schema_version: 3; pricing: PricingPayloadV3 });

export type DaySelectorKind = DaySelector["kind"];
export interface EditableScheduleWindow {
  selectorKind: DaySelectorKind;
  weekdays: number[];
  start: string;
  end: string;
}

export interface PricingProfileEditorState extends EditableProfileFields {
  effectiveFromUtc: string;
  timezone: string;
  windows: EditableScheduleWindow[];
}

export type BuildPricingResult =
  | { ok: true; effectiveFrom: number; pricing: PricingPayload }
  | { ok: false; issues: PricingEditorIssue[] };

export function createEmptyPricingEditor(
  scene: BillingScene,
): PricingProfileEditorState {
  return {
    effectiveFromUtc: new Date(Date.now() + 5 * 60_000).toISOString(),
    mode: "STANDARD",
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
    tierBasis: null,
    base: {
      threshold: "0",
      items: initialSelectorIds(scene).map(createPriceItem),
    },
    tiers: [],
    windows: [],
  };
}

export function splitCrossMidnightWindow(
  state: PricingProfileEditorState,
  index: number,
): boolean {
  const window = state.windows[index];
  if (!window) return false;
  try {
    const start = parseMinuteOfDay(window.start);
    const end = parseMinuteOfDay(window.end, true);
    if (start <= end || end === 1_440) return false;
    const days =
      window.selectorKind === "EVERY_DAY"
        ? [1, 2, 3, 4, 5, 6, 7]
        : window.selectorKind === "WEEKDAYS"
          ? [1, 2, 3, 4, 5]
          : window.selectorKind === "WEEKENDS"
            ? [6, 7]
            : window.weekdays;
    const nextDays = [
      ...new Set(days.map((day) => (day === 7 ? 1 : day + 1))),
    ].sort((a, b) => a - b);
    state.windows.splice(
      index,
      1,
      {
        ...window,
        selectorKind: "EXPLICIT_DAYS",
        weekdays: [...days],
        end: "24:00",
      },
      {
        ...window,
        selectorKind: "EXPLICIT_DAYS",
        weekdays: nextDays,
        start: "00:00",
      },
    );
    return true;
  } catch {
    return false;
  }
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

function buildSelector(window: EditableScheduleWindow): DaySelector {
  if (window.selectorKind !== "EXPLICIT_DAYS")
    return { kind: window.selectorKind };
  const weekdays = [...new Set(window.weekdays)].sort((a, b) => a - b);
  if (!weekdays.length || weekdays.some((day) => day < 1 || day > 7))
    throw new Error("Explicit weekdays must contain values from 1 through 7");
  return { kind: "EXPLICIT_DAYS", weekdays };
}

function buildWindows(
  editable: EditableScheduleWindow[],
  issues: PricingEditorIssue[],
): ScheduleWindow[] {
  if (!editable.length || editable.length > 64)
    pushIssue(
      issues,
      "scheduled.windows",
      "count",
      "Scheduled pricing requires 1 to 64 windows",
    );
  const occupied = new Set<string>();
  return editable.flatMap((window, index) => {
    try {
      const start = parseMinuteOfDay(window.start);
      const end = parseMinuteOfDay(window.end, true);
      if (start >= end)
        throw new Error("Cross-midnight windows must be split into two rows");
      const daySelector = buildSelector(window);
      const days =
        daySelector.kind === "EVERY_DAY"
          ? [1, 2, 3, 4, 5, 6, 7]
          : daySelector.kind === "WEEKDAYS"
            ? [1, 2, 3, 4, 5]
            : daySelector.kind === "WEEKENDS"
              ? [6, 7]
              : daySelector.weekdays;
      for (const day of days)
        for (let minute = start; minute < end; minute += 1) {
          const keyValue = `${day}:${minute}`;
          if (occupied.has(keyValue))
            throw new Error("Schedule windows overlap");
          occupied.add(keyValue);
        }
      return [
        { day_selector: daySelector, start_minute: start, end_minute: end },
      ];
    } catch (error) {
      pushIssue(issues, `scheduled.windows[${index}]`, "invalid_window", error);
      return [];
    }
  });
}

export function buildPricingPayload(
  state: PricingProfileEditorState,
  scene: BillingScene,
  now = Date.now(),
): BuildPricingResult {
  const issues: PricingEditorIssue[] = [];
  let effectiveFrom = now;
  try {
    effectiveFrom = parseEffectiveFrom(state.effectiveFromUtc, now);
  } catch (error) {
    pushIssue(issues, "effective_from", "invalid_time", error);
  }
  const primary = buildProfile(state, scene, false, issues);
  let pricing: PricingPayload;
  if (state.mode === "STANDARD")
    pricing = { standard: primary, scheduled: null };
  else {
    try {
      new Intl.DateTimeFormat("en", { timeZone: state.timezone }).format(0);
    } catch (error) {
      pushIssue(issues, "scheduled.timezone", "iana_timezone", error);
    }
    pricing = {
      standard: null,
      scheduled: {
        default_profile: primary,
        alternate_profile: buildProfile(state, scene, true, issues),
        timezone: state.timezone,
        windows: buildWindows(state.windows, issues),
      },
    };
  }
  return issues.length
    ? { ok: false, issues }
    : { ok: true, effectiveFrom, pricing };
}

export function hydratePricingEditor(
  version: LegacyRateCardVersionDetail,
): PricingProfileEditorState {
  if (version.pricing_schema_version !== 2)
    throw new Error("Legacy V2 editor cannot hydrate a V3 version");
  const scheduled = version.pricing.scheduled;
  const primary = version.pricing.standard ?? scheduled?.default_profile;
  if (!primary) throw new Error("Pricing Version has no profile");
  const alternate = scheduled?.alternate_profile;
  return {
    effectiveFromUtc: new Date(
      Math.max(Date.now() + 5 * 60_000, version.effective_from),
    ).toISOString(),
    mode: scheduled ? "SCHEDULED" : "STANDARD",
    timezone: scheduled?.timezone ?? "UTC",
    tierBasis: primary.tier_basis ? { ...primary.tier_basis } : null,
    base: editableBand(primary.base, alternate?.base),
    tiers: primary.tiers.map((band, index) =>
      editableBand(band, alternate?.tiers[index]),
    ),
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
