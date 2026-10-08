import type {
  StatisticsMoneySummary,
  StatisticsPage,
  StatisticsKnownQuantity,
  StatisticsTokenTotals,
} from "@/services/types/statistics";
import { formatPicoAmountString, picosToChartNumber } from "./exactAmounts.ts";

export type StatisticsDisplayState = "BUILDING" | "LAGGING" | "UNKNOWN" | "PARTIAL" | "COMPLETE";

export function tokenValueState(
  knownLowerBound: string,
  quantities: StatisticsKnownQuantity[],
): { known: string | null; partial: boolean } {
  const hasKnown = quantities.some((quantity) => quantity.known_samples > 0);
  const unknown = quantities.some((quantity) => quantity.unknown_samples > 0);
  return {
    known: unknown && !hasKnown ? null : knownLowerBound,
    partial: unknown && hasKnown,
  };
}

export function moneyDisplayState(
  money: StatisticsMoneySummary,
  projection: StatisticsPage["current"]["projection"],
): StatisticsDisplayState {
  if (projection.mode === "BUILDING") return "BUILDING";
  if (projection.mode === "LAGGING") return "LAGGING";
  if (money.complete) return "COMPLETE";
  return money.known_usd_components ? "PARTIAL" : "UNKNOWN";
}

export function quantityChartValue(quantity: {
  known_sum: string;
  known_samples: number;
  unknown_samples: number;
}): number | null {
  if (quantity.known_samples === 0 && quantity.unknown_samples > 0) return null;
  const numeric = Number(quantity.known_sum);
  return Number.isFinite(numeric) ? numeric : null;
}

export function tokenTrendSeries(trend: StatisticsPage["current"]["trend"]): {
  uncached: (number | null)[];
  cacheWrite: (number | null)[];
  cacheRead: (number | null)[];
  output: (number | null)[];
} {
  const get = (key: keyof Pick<StatisticsTokenTotals, "uncached_input" | "cache_write_input" | "cache_read_input" | "output">) =>
    trend.map((point) => quantityChartValue(point.totals.tokens[key]));
  return {
    uncached: get("uncached_input"),
    cacheWrite: get("cache_write_input"),
    cacheRead: get("cache_read_input"),
    output: get("output"),
  };
}

export function requestTrendSeries(trend: StatisticsPage["current"]["trend"]): {
  total: number[];
  success: number[];
  failure: number[];
} {
  return {
    total: trend.map((point) => point.totals.requests.total),
    success: trend.map((point) => point.totals.requests.success),
    failure: trend.map((point) => point.totals.requests.error+point.totals.requests.cancelled),
  };
}

export function moneyTrendSeries(trend: StatisticsPage["current"]["trend"], metric:StatisticsPage["metric"]="VALUATION"): (number | null)[] {
  return trend.map((point) => picosToChartNumber(selectedMoney(point.totals,metric).usd_value_picos));
}

export function ttftTrendSeries(trend: StatisticsPage["current"]["trend"]): (number | null)[] {
  return trend.map((point) => {
    const timing = point.totals.quality.ttft;
    if (timing.valid_samples === 0) return null;
    const value = Number(timing.sum_ms) / timing.valid_samples;
    return Number.isFinite(value) ? value : null;
  });
}

export function exactMoneyTooltip(money: StatisticsMoneySummary): string | null {
  return formatPicoAmountString(money.known_usd_picos, "USD");
}

export function formatAverageMs(sum: string, count: number, fractionalDigits = 1): string | null {
  if (!/^\d+$/.test(sum) || !Number.isSafeInteger(count) || count <= 0) return null;
  if (!Number.isInteger(fractionalDigits) || fractionalDigits < 0 || fractionalDigits > 3) return null;
  const scale = 10n ** BigInt(fractionalDigits);
  const denominator = BigInt(count);
  const rounded = (BigInt(sum) * scale * 2n + denominator) / (2n * denominator);
  const whole = rounded / scale;
  const fraction = fractionalDigits
    ? `.${(rounded % scale).toString().padStart(fractionalDigits, "0")}` : "";
  return `${whole}${fraction}`;
}

export function selectedMoney(totals:StatisticsPage["current"]["totals"],metric:StatisticsPage["metric"]):StatisticsMoneySummary {
  if(metric==="VALUATION") return totals.valuation;
  if(metric==="COST") return totals.cost;
  if(totals.wallet_usd===null) throw new Error("Wallet debit is available only in REQUEST view");
  return totals.wallet_usd;
}
export function modelRowIdentity(row:StatisticsPage["models"]["items"][number]):string {
  return `${row.group.kind}:${row.group.id ?? ""}`;
}
