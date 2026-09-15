import type {
  ModelKind,
  RateCardDetail,
  RateCardVersionDetail,
  UsageMeter,
  UsageSample,
} from "../../../services/types/index";
import type { PricingProfileEditorState } from "./pricingProfileEditor.ts";
import {
  formatPicoAmount,
  parsePicoAmount,
  parseSafeInteger,
} from "./rateCardNumbers.ts";

export interface RateCardLifecycleCapabilities {
  canArchive: boolean;
  canDelete: boolean;
  canCreateVersion: boolean;
  cancellableVersionIds: number[];
  reusableVersions: RateCardVersionDetail[];
}

export function buildRateCardLifecycleCapabilities(
  detail: RateCardDetail,
): RateCardLifecycleCapabilities {
  const uncancelled = detail.versions.filter((version) => version.phase !== "CANCELLED");
  const hasEffectiveHistory = uncancelled.some(
    (version) => version.phase === "CURRENT" || version.phase === "HISTORICAL",
  );
  const hasLiveFuture = uncancelled.some((version) => version.phase === "FUTURE");
  return {
    canArchive: detail.state === "ACTIVE",
    canDelete:
      !hasEffectiveHistory &&
      !hasLiveFuture &&
      detail.binding_count === 0,
    canCreateVersion: detail.state === "ACTIVE" && !hasLiveFuture,
    cancellableVersionIds: detail.versions
      .filter((version) => version.phase === "FUTURE")
      .map((version) => version.id),
    reusableVersions: detail.versions,
  };
}

export interface RateCardMetadataDraft {
  name: string;
  description: string | null | undefined;
}

function normalizePicoText(value: unknown): string {
  const raw = String(value ?? "").trim();
  if (!raw) return "";
  try {
    return formatPicoAmount(parsePicoAmount(raw));
  } catch {
    return raw;
  }
}

function normalizeIntegerText(value: unknown, min: number): string {
  const raw = String(value ?? "").trim();
  if (!raw) return "";
  try {
    return String(parseSafeInteger(raw, { min }));
  } catch {
    return raw;
  }
}

function normalizeBand(
  band: PricingProfileEditorState["base"],
  isBase: boolean,
) {
  return {
    threshold: normalizeIntegerText(band.threshold, isBase ? 0 : 1),
    items: band.items.map((item) => ({
      meter: item.meter,
      primaryAmount: normalizePicoText(item.primaryAmount),
      alternateAmount: normalizePicoText(item.alternateAmount),
      pricingQuantity: normalizeIntegerText(item.pricingQuantity, 1),
      chargeTrigger: item.chargeTrigger ?? null,
    })),
  };
}

export function buildRateCardMetadataSnapshot(
  metadata: RateCardMetadataDraft,
): string {
  return JSON.stringify({
    name: String(metadata.name ?? "").trim(),
    description: String(metadata.description ?? "").trim() || null,
  });
}

export function buildRateCardEditorSnapshot(
  editor: PricingProfileEditorState,
): string {
  return JSON.stringify({
    effectiveFromUtc: String(editor.effectiveFromUtc ?? "").trim(),
    mode: editor.mode,
    timezone: String(editor.timezone ?? "").trim(),
    base: normalizeBand(editor.base, true),
    tiers: editor.tiers.map((tier) => normalizeBand(tier, false)),
    windows: editor.windows.map((window) => ({
      selectorKind: window.selectorKind,
      weekdays: [...new Set(window.weekdays.map(Number))].sort(
        (left, right) => left - right,
      ),
      start: String(window.start ?? "").trim(),
      end: String(window.end ?? "").trim(),
    })),
  });
}

export interface PreviewUsageInput {
  value: string;
  unavailable: boolean;
}

export type PreviewUsageInputs = Record<UsageMeter, PreviewUsageInput>;

export function defaultPreviewSource(_versions: RateCardVersionDetail[]): string {
  return "INLINE";
}

export type RateCardPreviewPresetKey =
  | "normal"
  | "cache"
  | "cacheWrite"
  | "large"
  | "request"
  | "image";

export interface RateCardPreviewPreset {
  key: RateCardPreviewPresetKey;
  usage: UsageSample;
}

export function rateCardPreviewPresets(modelKind: ModelKind): RateCardPreviewPreset[] {
  if (modelKind !== "CHAT") {
    return [
      { key: "normal", usage: { "token.uncached_input": 1_000, "request.count": 1 } },
      { key: "large", usage: { "token.uncached_input": 1_000_000, "request.count": 1 } },
      { key: "request", usage: { "request.count": 1 } },
    ];
  }
  return [
    { key: "normal", usage: { "token.uncached_input": 1_000, "token.output": 500, "request.count": 1 } },
    { key: "cache", usage: { "token.uncached_input": 200, "token.cache_read": 800, "token.output": 300, "request.count": 1 } },
    { key: "cacheWrite", usage: { "token.cache_write": 1_000, "token.output": 300, "request.count": 1 } },
    { key: "large", usage: { "token.uncached_input": 1_000_000, "token.output": 10_000, "request.count": 1 } },
    { key: "request", usage: { "request.count": 1 } },
    { key: "image", usage: { "request.count": 1, "image.input_count": 1, "image.output_count": 1 } },
  ];
}

export function createPreviewUsageInputs(): PreviewUsageInputs {
  return {
    "token.uncached_input": { value: "0", unavailable: false },
    "token.cache_write": { value: "0", unavailable: false },
    "token.cache_read": { value: "0", unavailable: false },
    "token.output": { value: "0", unavailable: false },
    "request.count": { value: "1", unavailable: false },
    "image.input_count": { value: "0", unavailable: false },
    "image.output_count": { value: "0", unavailable: false },
  };
}

export function buildPreviewUsage(
  inputs: PreviewUsageInputs,
  applicableMeters: UsageMeter[],
): { ok: true; usage: Partial<Record<UsageMeter, number | null>> } | { ok: false; meter: UsageMeter; message: string } {
  const usage: Partial<Record<UsageMeter, number | null>> = {};
  for (const meter of applicableMeters) {
    const input = inputs[meter];
    if (meter === "request.count") {
      if (input.unavailable || input.value.trim() !== "1") {
        return { ok: false, meter, message: "request.count must be the known value 1" };
      }
      usage[meter] = 1;
      continue;
    }
    if (input.unavailable) {
      usage[meter] = null;
      continue;
    }
    try {
      usage[meter] = parseSafeInteger(input.value, { min: 0 });
    } catch (error) {
      return {
        ok: false,
        meter,
        message: error instanceof Error ? error.message : String(error),
      };
    }
  }
  return { ok: true, usage };
}
