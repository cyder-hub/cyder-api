import type { RequestCostComponent, RequestEvidenceRuntime, RequestRecordDetail, RequestUsdProjection } from "@/services/types";
import { formatPicoAmountString } from "../../../utils/exactAmounts.ts";

export { formatPicoAmountString } from "../../../utils/exactAmounts.ts";

const PICOS_PER_UNIT = 1_000_000_000_000n;

function exactDecimal(value: number, scale: bigint, fractionWidth: number): string | null {
  if (!Number.isSafeInteger(value)) return null;
  const integer = BigInt(value);
  const sign = integer < 0n ? "-" : "";
  const absolute = integer < 0n ? -integer : integer;
  const whole = absolute / scale;
  const rawFraction = (absolute % scale).toString().padStart(fractionWidth, "0");
  const fraction = rawFraction.replace(/0+$/, "");
  return `${sign}${whole}${fraction ? `.${fraction}` : ".00"}`;
}

export function formatPicoAmount(
  amountPicos: number | null | undefined,
  currency?: string | null,
): string | null {
  if (amountPicos == null) return null;
  const decimal = exactDecimal(amountPicos, PICOS_PER_UNIT, 12);
  if (decimal === null) return null;
  return currency ? `${currency} ${decimal}` : decimal;
}

export interface RequestMoneyCoverage {
  amounts: { currency: string; amount: string }[];
  unknownComponents: number;
  applicableComponents: number;
}

function summarizeComponents(
  components: RequestCostComponent[],
  include: (component: RequestCostComponent) => boolean,
): RequestMoneyCoverage {
  const totals = new Map<string, bigint>();
  let unknownComponents = 0;
  let applicableComponents = 0;
  for (const component of components) {
    if (!include(component)) continue;
    applicableComponents += 1;
    const amount = component.valuation_amount_picos;
    const currency = component.source_currency_code;
    if (amount == null || !currency || !/^-?\d+$/.test(amount)) {
      unknownComponents += 1;
      continue;
    }
    totals.set(currency, (totals.get(currency) ?? 0n) + BigInt(amount));
    if (component.rating_status !== "RATED") unknownComponents += 1;
  }
  return {
    amounts: [...totals].sort(([a], [b]) => a.localeCompare(b)).map(([currency, picos]) => ({
      currency,
      amount: formatPicoAmountString(picos.toString(), currency)!,
    })),
    unknownComponents,
    applicableComponents,
  };
}

function summarizeUsd(
  projection: RequestUsdProjection | null | undefined,
  include: (ordinal: number) => boolean,
  allowEmptyZero = false,
): { amount: string | null; unknownComponents: number } {
  if (!projection) return { amount: null, unknownComponents: 0 };
  const rows = projection.components.filter((component) => include(component.component_ordinal));
  if (!rows.length) {
    return { amount: allowEmptyZero && projection.usd_amount_picos === "0" ? formatPicoAmountString("0", "USD") : null, unknownComponents: 0 };
  }
  let subtotal = 0n;
  let known = 0;
  let unknownComponents = 0;
  for (const row of rows) {
    if (row.usd_amount_picos == null || !/^-?\d+$/.test(row.usd_amount_picos)) {
      unknownComponents += 1;
    } else {
      subtotal += BigInt(row.usd_amount_picos);
      known += 1;
    }
  }
  return {
    amount: known ? formatPicoAmountString(subtotal.toString(), "USD") : null,
    unknownComponents,
  };
}

export function requestFinancialPresentation(record: RequestRecordDetail) {
  const valuation = summarizeComponents(record.cost_components, () => true);
  const cost = summarizeComponents(
    record.cost_components,
    (component) => component.cost_attribution === "INCLUDED",
  );
  const debit = record.wallet_debit;
  const included = new Set(record.cost_components
    .filter((component) => component.cost_attribution === "INCLUDED")
    .map((component) => component.component_ordinal));
  const valued = new Set(record.cost_components
    .filter((component) => component.valuation_applicable !== false)
    .map((component) => component.component_ordinal));
  const valuationUsd = summarizeUsd(record.valuation_usd, (ordinal) => valued.has(ordinal));
  const costUsd = included.size
    ? summarizeUsd(record.valuation_usd, (ordinal) => included.has(ordinal) && valued.has(ordinal))
    : { amount: null, unknownComponents: 0 };
  const walletUsd = summarizeUsd(record.wallet_usd, () => true, true);
  const zeroSettlement = !debit && record.credit_settlement?.status === "SETTLED"
    && record.credit_settlement.converted_amount_picos === 0
    && !!record.credit_settlement.account_currency_code;
  const allocations = debit?.breakdown_complete
    ? new Map(debit.components.map((component) => [component.component_ordinal, component.amount_picos]))
    : zeroSettlement
      ? new Map(record.credit_settlement!.components
          .filter((component) => component.converted_amount_picos === 0)
          .map((component) => [component.component_ordinal, "0"]))
      : new Map<number, string>();
  return {
    valuation,
    cost,
    valuationUsd,
    costUsd,
    walletUsd,
    unclassifiedComponents: record.cost_components.filter(
      (component) => component.cost_attribution === "UNCLASSIFIED",
    ).length,
    walletDebit: debit
      ? formatPicoAmountString(debit.amount_picos, debit.account_currency_code)
      : zeroSettlement
        ? formatPicoAmountString("0", record.credit_settlement!.account_currency_code)
        : null,
    walletDebitBreakdownComplete: debit?.breakdown_complete ?? false,
    components: record.cost_components.map((component) => ({
      ordinal: component.component_ordinal,
      valuation: formatPicoAmountString(
        component.valuation_amount_picos,
        component.source_currency_code,
      ),
      costAttribution: component.cost_attribution,
      walletDebitEnabled: component.wallet_debit_enabled,
      walletDebit: debit || zeroSettlement
        ? formatPicoAmountString(
            allocations.get(component.component_ordinal),
            debit?.account_currency_code ?? record.credit_settlement?.account_currency_code,
          )
        : null,
    })),
  };
}

export function formatCostInteger(value: number | null | undefined): string | null {
  return value != null && Number.isSafeInteger(value) ? String(value) : null;
}

export function formatCostUtc(timestamp: number | null | undefined): string | null {
  if (timestamp == null || !Number.isSafeInteger(timestamp) || timestamp < 0) {
    return null;
  }
  const date = new Date(timestamp);
  return Number.isNaN(date.getTime())
    ? null
    : date.toISOString().replace(/(?:\.000)?Z$/, " UTC");
}

export function evidenceRuntimeNeedsAttention(runtime: RequestEvidenceRuntime): boolean {
  return (
    runtime.degraded ||
    !runtime.accepting ||
    runtime.lifecycle !== "OPEN" ||
    runtime.gap_total > 0 ||
    runtime.permanent_failures > 0 ||
    runtime.retry_exhausted > 0 ||
    runtime.worker_panics > 0
  );
}

export interface CostFactClientError {
  status: number | null;
  code: number | null;
  message: string;
}

export function normalizeCostFactError(
  error: unknown,
  fallback = "CostFact operation failed",
): CostFactClientError {
  const response =
    error && typeof error === "object" && "response" in error
      ? (error as {
          response?: { status?: unknown; data?: { code?: unknown; msg?: unknown } };
        }).response
      : undefined;
  const status = typeof response?.status === "number" ? response.status : null;
  const code = typeof response?.data?.code === "number" ? response.data.code : null;
  const responseMessage =
    typeof response?.data?.msg === "string" && response.data.msg.trim()
      ? response.data.msg
      : null;
  const errorMessage =
    error instanceof Error && error.message.trim() ? error.message : null;
  return {
    status,
    code,
    message: responseMessage ?? errorMessage ?? fallback,
  };
}

export function isCostRequestAbort(error: unknown): boolean {
  if (!error || typeof error !== "object") return false;
  const candidate = error as { name?: unknown; code?: unknown };
  return (
    candidate.name === "AbortError" ||
    candidate.name === "CanceledError" ||
    candidate.code === "ERR_CANCELED"
  );
}
