import type {
  RateCardDetail,
  RateCardVersionDetail,
  UsageMeter,
} from "../../../services/types/index";
import { parseSafeInteger } from "./rateCardNumbers.ts";

export interface RateCardLifecycleCapabilities {
  canArchive: boolean;
  canRestore: boolean;
  canDelete: boolean;
  canCreateDraft: boolean;
  cancellableVersionIds: number[];
  draftSourceVersions: RateCardVersionDetail[];
}

export function buildRateCardLifecycleCapabilities(
  detail: RateCardDetail,
): RateCardLifecycleCapabilities {
  const draft = detail.versions.find((version) => version.state === "DRAFT");
  const immutableVersions = detail.versions.filter(
    (version) => version.state === "PUBLISHED" || version.state === "CANCELLED",
  );
  return {
    canArchive: detail.state === "ACTIVE" && !draft,
    canRestore: detail.state === "ARCHIVED",
    canDelete:
      detail.state === "ACTIVE" &&
      !draft &&
      immutableVersions.length === 0 &&
      detail.binding_count === 0,
    canCreateDraft:
      detail.state === "ACTIVE" && !draft && immutableVersions.length > 0,
    cancellableVersionIds: detail.versions
      .filter(
        (version) =>
          version.state === "PUBLISHED" && version.phase === "FUTURE",
      )
      .map((version) => version.id),
    draftSourceVersions: immutableVersions,
  };
}

export interface PreviewUsageInput {
  value: string;
  unavailable: boolean;
}

export type PreviewUsageInputs = Record<UsageMeter, PreviewUsageInput>;

export function defaultPreviewSource(
  hasDraft: boolean,
  versions: RateCardVersionDetail[],
): string {
  return hasDraft ? "DRAFT" : String(versions[0]?.id ?? "");
}

export function createPreviewUsageInputs(): PreviewUsageInputs {
  return {
    "token.uncached_input": { value: "0", unavailable: false },
    "token.cache_write": { value: "0", unavailable: false },
    "token.cache_read": { value: "0", unavailable: false },
    "token.output": { value: "0", unavailable: false },
    "request.count": { value: "0", unavailable: false },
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
