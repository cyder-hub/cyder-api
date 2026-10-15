import type {
  RateCardDetail,
  RateCardVersionDetail,
  RateCardVersionPhase,
  RateCardVersionProjection,
} from "../../../services/types/index";
import type { PricingProfileV4EditorState } from "./pricingProfileV4Editor.ts";

export interface RateCardLifecycleCapabilities {
  canCreateVersion: boolean;
  cancellableVersionIds: number[];
  currentVersion: RateCardVersionDetail | null;
  futureVersions: RateCardVersionDetail[];
  historyVersions: RateCardVersionDetail[];
}

export function rateCardVersionProjections(
  detail: RateCardDetail,
  now = Date.now(),
): RateCardVersionProjection[] {
  const active = detail.versions
    .filter((version) => version.cancelled_at === null)
    .sort((left, right) => left.effective_from - right.effective_from || left.created_at - right.created_at || left.id - right.id);
  const effective = active.filter((version) => version.effective_from <= now);
  const currentId = effective.at(-1)?.id ?? null;
  return [...detail.versions]
    .sort((left, right) => right.effective_from - left.effective_from || right.created_at - left.created_at || right.id - left.id)
    .map((version) => {
      let phase: RateCardVersionPhase;
      if (version.cancelled_at !== null) phase = "CANCELLED";
      else if (version.id === currentId) phase = "CURRENT";
      else if (version.effective_from > now) phase = "FUTURE";
      else phase = "HISTORICAL";
      return { version, phase };
    });
}

export function buildRateCardLifecycleCapabilities(
  detail: RateCardDetail,
  now = Date.now(),
): RateCardLifecycleCapabilities {
  const versions = rateCardVersionProjections(detail, now);
  const futureVersions = versions
    .filter(({ phase }) => phase === "FUTURE")
    .map(({ version }) => version);
  return {
    canCreateVersion:
      detail.archived_at === null && futureVersions.length === 0,
    cancellableVersionIds: futureVersions.map((version) => version.id),
    currentVersion:
      versions.find(({ phase }) => phase === "CURRENT")?.version ?? null,
    futureVersions,
    historyVersions: versions
      .filter(({ phase }) => phase === "HISTORICAL" || phase === "CANCELLED")
      .map(({ version }) => version),
  };
}

function normalize(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(normalize);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value)
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([key, nested]) => [key, normalize(nested)]),
    );
  }
  return typeof value === "string" ? value.trim() : value;
}

export function buildRateCardEditorSnapshot(
  editor: PricingProfileV4EditorState,
): string {
  return JSON.stringify(normalize(editor));
}
