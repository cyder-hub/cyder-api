import type { SavedOwnerBilling, SavedRequestCharge, SavedPriceAmounts, PricingStatus, SavedUsage, SavedImage, SavedPrice, SavedPricingIssue } from "@/services/types/recordBilling";

export type RecordUsageLabelKey =
  | "requestCount"
  | "uncachedInput"
  | "cacheRead"
  | "cacheWrite"
  | "input"
  | "output"
  | "reasoningOutput"
  | "referenceImages"
  | "maskImages"
  | "outputImages"
  | "other";

type UsageKeyTuple = {
  measure?: string | null;
  direction?: string | null;
  modality?: string | null;
  cache_kind?: string | null;
  purpose?: string | null;
};

/** Short operator-facing name for one usage selector. */
export function recordUsageLabelKey(
  tuple: UsageKeyTuple & { selector_kind?: string | null },
): RecordUsageLabelKey {
  if (tuple.selector_kind === "REQUEST_COUNT") return "requestCount";
  const measure = tuple.measure ?? "";
  const direction = tuple.direction ?? "";
  const cache = tuple.cache_kind ?? "";
  const purpose = tuple.purpose ?? "";
  if (measure === "TOKEN") {
    if (direction === "OUTPUT") {
      return purpose === "REASONING" ? "reasoningOutput" : "output";
    }
    if (direction === "INPUT") {
      if (cache === "UNCACHED") return "uncachedInput";
      if (cache === "READ") return "cacheRead";
      if (cache === "WRITE") return "cacheWrite";
      return "input";
    }
    return "other";
  }
  if (measure === "IMAGE") {
    if (direction === "OUTPUT") return "outputImages";
    if (purpose === "REFERENCE_IMAGE") return "referenceImages";
    if (purpose === "MASK_IMAGE") return "maskImages";
    return "other";
  }
  return "other";
}

export interface SavedUsageRow {
  key: string;
  labelKey: RecordUsageLabelKey;
  quantity: string | null;
  detail: boolean;
  measure: "TOKEN" | "IMAGE" | "REQUEST_COUNT";
  price: SavedPrice | null;
  unknownReason: string | null;
  image: SavedImage | null;
  issues: SavedPricingIssue[];
}

/** Usage and its saved price are one row. No selector join or current Catalog read. */
export function savedUsageRows(owner: SavedOwnerBilling, requestCharge?: SavedRequestCharge | null): SavedUsageRow[] {
  const rows: SavedUsageRow[] = (owner.usage ?? []).map((usage, index) => ({
    key: `usage-${index}`, labelKey: recordUsageLabelKey(usage), quantity: usage.quantity ?? null,
    detail: usage.accounting_role === "DETAIL", measure: usage.measure, price: usage.price ?? null,
    unknownReason: usage.unknown_reason ?? null, image: null, issues: usage.issues ?? [],
  }));
  for (const image of owner.images ?? []) rows.push({
    key: `image-${image.result_id}`, labelKey: "outputImages", quantity: "1", detail: false,
    measure: "IMAGE", price: image.price ?? null, unknownReason: null, image, issues: image.issues ?? [],
  });
  if (requestCharge) rows.unshift({ key: "request", labelKey: "requestCount", quantity: "1", detail: false,
    measure: "REQUEST_COUNT", price: requestCharge, unknownReason: null, image: null, issues: requestCharge.issues ?? [] });
  return rows;
}

/** Sum saved line picos, then apply the saved factor once with the domain's half-up rounding. */
export function savedOwnerSubtotals(owner: SavedOwnerBilling, status: PricingStatus, requestCharge?: SavedRequestCharge | null): SavedPriceAmounts {
  const unknown = { subtotal_before_picos: null, subtotal_after_picos: null };
  if (status === "UNRATED" || status === "RATING_FAILED") return unknown;
  const factor = owner.adjustment_factor_ppm ?? 1_000_000;
  if (!Number.isSafeInteger(factor) || factor < 0 || factor > 10_000_000) return unknown;
  let sum = 0n;
  for (const row of savedUsageRows(owner, requestCharge)) {
    if (row.price === null) continue;
    if (!/^(0|[1-9]\d*)$/.test(row.price.amount_picos)) return unknown;
    sum += BigInt(row.price.amount_picos);
  }
  if (status === "NOT_BILLABLE" && sum !== 0n) return unknown;
  const after = (sum * BigInt(factor) + 500_000n) / 1_000_000n;
  if (after > 9_223_372_036_854_775_807n) return unknown;
  return { subtotal_before_picos: sum.toString(), subtotal_after_picos: after.toString() };
}

export function usageQuantitiesNeedingAttention(owner: SavedOwnerBilling): SavedUsage[] {
  return (owner.usage ?? []).filter(usage => usage.quantity === undefined);
}
