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
  projection: StatisticsPage["projection"],
): StatisticsDisplayState {
  if (projection.mode === "BUILDING") return "BUILDING";
  if (projection.mode === "LAGGING") return "LAGGING";
  if (money.complete) return "COMPLETE";
  return money.usd_known_count ? "PARTIAL" : "UNKNOWN";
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

export function tokenTrendSeries(trend: StatisticsPage["trend"]): {
  uncached: (number | null)[];
  cacheWrite: (number | null)[];
  cacheRead: (number | null)[];
  output: (number | null)[];
} {
  const get = (key: keyof Pick<StatisticsTokenTotals, "uncached_input" | "cache_write_input" | "cache_read_input" | "output">) =>
    trend.map((point) => quantityChartValue(point.token[key]));
  return {
    uncached: get("uncached_input"),
    cacheWrite: get("cache_write_input"),
    cacheRead: get("cache_read_input"),
    output: get("output"),
  };
}

export function requestTrendSeries(trend: StatisticsPage["trend"]): {
  total: number[];
  success: number[];
  failure: number[];
} {
  return {
    total: trend.map((point) => point.request.total_count),
    success: trend.map((point) => point.request.success_count),
    failure: trend.map((point) => point.request.failure_count),
  };
}

export function moneyTrendSeries(trend: StatisticsPage["trend"]): (number | null)[] {
  return trend.map((point) => picosToChartNumber(point.money.usd_value_picos));
}

export function ttftTrendSeries(trend: StatisticsPage["trend"]): (number | null)[] {
  return trend.map((point) => {
    const timing = point.request.ttft_ms;
    if (timing.count === 0) return null;
    const value = Number(timing.sum) / timing.count;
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
