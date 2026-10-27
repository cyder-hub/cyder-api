import type {
  StatisticsMoneySummary,
  StatisticsPage,
  StatisticsKnownQuantity,
} from "@/services/types/statistics";
import { formatPicoAmountString, picosToChartNumber } from "./exactAmounts.ts";

export type StatisticsDisplayState = "UNKNOWN" | "PARTIAL" | "COMPLETE";

/** Rendering-only fill; saved Unknown/partial coverage remains unchanged. */
export function zeroFilledSeries(values: (number | null | undefined)[]): number[] {
  return values.length ? values.map(value => value != null && Number.isFinite(value) ? value : 0) : [0, 0];
}

export function tokenValueState(
  knownLowerBound: string,
  quantities: StatisticsKnownQuantity[],
): { known: string | null; partial: boolean } {
  const hasKnown = quantities.some((quantity) => BigInt(quantity.known_samples) > 0n);
  const unknown = quantities.some((quantity) => BigInt(quantity.unknown_samples) > 0n);
  return {
    known: hasKnown ? knownLowerBound : null,
    partial: unknown && hasKnown,
  };
}

export function moneyDisplayState(
  money: StatisticsMoneySummary,
): StatisticsDisplayState {
  if (money.complete) return "COMPLETE";
  return BigInt(money.known_usd_components) > 0n ? "PARTIAL" : "UNKNOWN";
}

export function quantityChartValue(quantity: {
  known_sum: string;
  known_samples: string;
  unknown_samples: string;
}): number | null {
  if (BigInt(quantity.known_samples) === 0n) return null;
  const numeric = Number(quantity.known_sum);
  return Number.isFinite(numeric) ? numeric : null;
}

export function tokenTrendSeries(trend: StatisticsPage["current"]["trend"]): {
  input: (number | null)[]; cacheRead: (number | null)[]; output: (number | null)[];
} {
  const get = (key: "input_tokens" | "cache_read_input_tokens" | "output_tokens") => trend.map(point => quantityChartValue(point.totals.usage[key]));
  return { input: get("input_tokens"), cacheRead: get("cache_read_input_tokens"), output: get("output_tokens") };
}

export function requestTrendSeries(trend: StatisticsPage["current"]["trend"]): {
  total: number[]; success: number[]; failure: number[];
} {
  return {
    total: trend.map(point => Number(point.totals.requests.total)),
    success: trend.map(point => Number(point.totals.requests.success)),
    failure: trend.map(point => Number(BigInt(point.totals.requests.error) + BigInt(point.totals.requests.cancelled))),
  };
}

export function moneyTrendSeries(trend: StatisticsPage["current"]["trend"], metric:StatisticsPage["metric"]="VALUATION"): (number | null)[] {
  return trend.map((point) => picosToChartNumber(selectedMoney(point.totals,metric).usd_value_picos));
}

export function ttftTrendSeries(trend: StatisticsPage["current"]["trend"]): (number | null)[] {
  return trend.map((point) => {
    const timing = point.totals.quality.ttft;
    if (BigInt(timing.valid_samples) === 0n) return null;
    const value = Number(timing.sum_ms) / Number(timing.valid_samples) / 1000;
    return Number.isFinite(value) ? value : null;
  });
}

export function exactMoneyTooltip(money: StatisticsMoneySummary): string | null {
  return formatPicoAmountString(money.known_usd_picos, "USD");
}

export function formatAverageMs(sum: string, count: string | number, fractionalDigits = 1): string | null {
  if (!/^\d+$/.test(sum) || !/^\d+$/.test(String(count)) || BigInt(count) <= 0n) return null;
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
  return totals.wallet_usd;
}
export function modelRowIdentity(row:StatisticsPage["models"]["items"][number]):string {
  return `${row.group.kind}:${row.group.id ?? ""}`;
}
