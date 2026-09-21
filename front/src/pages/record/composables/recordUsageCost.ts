import type {
  RequestCostLine,
  RequestRecordDetail,
  RequestUsageQuantity,
} from "@/services/types";
import { formatPicoAmount } from "./costPresentation.ts";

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

export interface RecordUsageCostRow {
  key: string;
  componentOrdinal: number;
  labelKey: RecordUsageLabelKey;
  /** Known quantity, or null when the evidence could not observe it. */
  quantity: number | null;
  /** Rate Card unit price for this selector, already formatted with currency. */
  unitPrice: string | null;
  /** Final amount charged for this line, already formatted with currency. */
  amount: string | null;
  /** Why an unknown quantity stayed unknown. */
  unknownReason: string | null;
}

export interface RecordUsageCostView {
  rows: RecordUsageCostRow[];
  /** Paid total, already formatted; null when nothing is chargeable. */
  total: string | null;
  free: boolean;
}

type UsageKeyTuple = {
  measure?: string | null;
  direction?: string | null;
  modality?: string | null;
  cache_kind?: string | null;
  purpose?: string | null;
  observation_scope?: string | null;
};

type Translate = (key: string, params?: Record<string, unknown>) => string;

function lineKey(componentOrdinal: number, tuple: UsageKeyTuple): string {
  return [
    componentOrdinal,
    tuple.measure ?? "",
    tuple.direction ?? "",
    tuple.modality ?? "",
    tuple.cache_kind ?? "",
    tuple.purpose ?? "",
    tuple.observation_scope ?? "",
  ].join("|");
}

function costLineTuple(line: RequestCostLine): UsageKeyTuple {
  return {
    measure: line.measure,
    direction: line.direction,
    modality: line.modality,
    cache_kind: line.cache_kind,
    purpose: line.purpose,
    observation_scope: line.observation_scope,
  };
}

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

function perUnitText(
  t: Translate,
  line: RequestCostLine,
  formatQuantity: (value: number) => string,
): string {
  if (line.selector_kind === "REQUEST_COUNT") {
    return t("recordV2.usageName.requestCount");
  }
  if (line.measure === "TOKEN") {
    return `${formatQuantity(line.pricing_quantity)} ${t("recordV2.tokensUnit")}`;
  }
  if (line.measure === "IMAGE") {
    return `${formatQuantity(line.pricing_quantity)} ${t("recordV2.imagesUnit")}`;
  }
  return formatQuantity(line.pricing_quantity);
}

/**
 * Joins the observed usage evidence with the priced Rate Card lines of a
 * request. Usage rows stay visible even when a component is free; the priced
 * columns stay empty in that case.
 */
export function buildRecordUsageCostView(
  record: RequestRecordDetail,
  t: Translate,
  formatQuantity: (value: number) => string,
): RecordUsageCostView {
  const currencyByComponent = new Map(
    record.cost_components.map((component) => [
      component.component_ordinal,
      component.source_currency_code,
    ]),
  );
  const linesByKey = new Map<string, RequestCostLine>();
  for (const line of record.cost_lines) {
    linesByKey.set(lineKey(line.component_ordinal, costLineTuple(line)), line);
  }

  const rows: RecordUsageCostRow[] = [];
  const usedLineKeys = new Set<string>();
  const quantities = [...record.usage_quantities].sort(
    (left, right) =>
      left.component_ordinal - right.component_ordinal ||
      left.quantity_ordinal - right.quantity_ordinal,
  );
  for (const quantity of quantities) {
    if (quantity.availability === "NOT_APPLICABLE") continue;
    if (quantity.availability === "KNOWN" && (quantity.quantity ?? 0) === 0) {
      continue;
    }
    const key = lineKey(quantity.component_ordinal, quantity);
    const line = linesByKey.get(key) ?? null;
    if (line) usedLineKeys.add(key);
    rows.push(
      buildRow(
        {
          key,
          componentOrdinal: quantity.component_ordinal,
          labelKey: recordUsageLabelKey(quantity),
          quantity:
            quantity.availability === "KNOWN" ? quantity.quantity : null,
          unknownReason:
            quantity.availability === "UNKNOWN"
              ? (quantity.unknown_reason ?? t("recordV2.unknownQuantity"))
              : null,
        },
        line,
        currencyByComponent,
        t,
        formatQuantity,
      ),
    );
  }

  for (const line of record.cost_lines) {
    const key = lineKey(line.component_ordinal, costLineTuple(line));
    if (usedLineKeys.has(key) || line.quantity === 0) continue;
    rows.push(
      buildRow(
        {
          key,
          componentOrdinal: line.component_ordinal,
          labelKey: recordUsageLabelKey({
            ...costLineTuple(line),
            selector_kind: line.selector_kind,
          }),
          quantity: line.quantity,
          unknownReason: null,
        },
        line,
        currencyByComponent,
        t,
        formatQuantity,
      ),
    );
  }

  const free =
    record.cost_components.length > 0 &&
    record.cost_components.every(
      (component) => component.rating_status === "FREE",
    );
  return { rows, total: free ? null : totalCost(record), free };
}

function buildRow(
  base: {
    key: string;
    componentOrdinal: number;
    labelKey: RecordUsageLabelKey;
    quantity: number | null;
    unknownReason: string | null;
  },
  line: RequestCostLine | null,
  currencyByComponent: Map<number, string | null>,
  t: Translate,
  formatQuantity: (value: number) => string,
): RecordUsageCostRow {
  if (!line) return { ...base, unitPrice: null, amount: null };
  const currency = currencyByComponent.get(line.component_ordinal) ?? null;
  const price = formatPicoAmount(line.unit_amount_picos, currency);
  return {
    ...base,
    unitPrice: price
      ? `${price} / ${perUnitText(t, line, formatQuantity)}`
      : null,
    amount: formatPicoAmount(line.amount_picos, currency),
  };
}

/** Compact paid total; mixed source currencies fall back to the USD projection. */
export function totalCost(record: RequestRecordDetail): string | null {
  const summary = record.cost;
  if (summary.single_source_currency && summary.known_source_amount_picos != null) {
    return formatPicoAmount(
      summary.known_source_amount_picos,
      summary.single_source_currency,
    );
  }
  if (summary.usd_amount_picos != null) {
    return formatPicoAmount(summary.usd_amount_picos, "USD");
  }
  return null;
}

export function isFreeCostRecord(record: RequestRecordDetail): boolean {
  return (
    record.cost_components.length > 0 &&
    record.cost_components.every(
      (component) => component.rating_status === "FREE",
    )
  );
}

export function usageQuantitiesNeedingAttention(
  record: RequestRecordDetail,
): RequestUsageQuantity[] {
  return record.usage_quantities.filter(
    (quantity) => quantity.availability === "UNKNOWN",
  );
}
