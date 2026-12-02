import type { AdminAmount, AdminCurrency, AdminMoneyMetric, AdminQuantile, AdminRate, AdminRatio, AdminSummary, AdminTrendPoint } from "../services/types/adminStatistics.ts";
import type { StatisticsKnownQuantity } from "../services/types/statistics.ts";
import { formatAggregatePicoAmount, formatPicoAmountString, formatSeconds } from "./exactAmounts.ts";

export const ADMIN_MONEY_METRICS: AdminMoneyMetric[] = ["pricing", "cost", "wallet"];
export type AdminChange = { kind: "UNAVAILABLE" } | { kind: "NEW" } | { kind: "RELATIVE"; numerator: bigint; denominator: bigint };
export function adminRelativeChange(current: string | null, previous: string | null): AdminChange {
  if (current === null || previous === null) return { kind: "UNAVAILABLE" };
  const c = BigInt(current), p = BigInt(previous);
  if (p === 0n) return c > 0n ? { kind: "NEW" } : { kind: "RELATIVE", numerator: 0n, denominator: 1n };
  return { kind: "RELATIVE", numerator: c - p, denominator: p };
}
export function adminSuccessChange(current: AdminRatio | null, previous: AdminRatio | null): AdminChange {
  if (!current || !previous || BigInt(current.denominator) === 0n || BigInt(previous.denominator) === 0n) return { kind: "UNAVAILABLE" };
  return { kind: "RELATIVE", numerator: BigInt(current.numerator) * BigInt(previous.denominator) - BigInt(previous.numerator) * BigInt(current.denominator), denominator: BigInt(current.denominator) * BigInt(previous.denominator) };
}
export function adminChangeText(change: AdminChange): string | null {
  if (change.kind !== "RELATIVE") return null;
  const sign = change.numerator < 0n ? "-" : change.numerator > 0n ? "+" : "";
  const absolute = change.numerator < 0n ? -change.numerator : change.numerator;
  const tenths = (absolute * 1000n * 2n + change.denominator) / (change.denominator * 2n);
  return `${tenths === 0n ? "" : sign}${tenths / 10n}${tenths % 10n ? `.${tenths % 10n}` : ""}%`;
}
export function adminQuantity(value: StatisticsKnownQuantity): { value: string | null; partial: boolean } {
  const missing = BigInt(value.unknown_samples) > 0n;
  return { value: missing && BigInt(value.known_samples) === 0n ? null : value.known_sum, partial: missing && BigInt(value.known_samples) > 0n };
}
export const adminUsdTotal = (amounts: AdminAmount[]): string => amounts.reduce((sum, amount) => sum + BigInt(amount.usd_amount_picos), 0n).toString();
export function adminMoneyComparison(current: AdminAmount[], previous: AdminAmount[]) {
  const currencies = [...new Set([...current, ...previous].filter(v => BigInt(v.amount_picos) !== 0n || BigInt(v.usd_amount_picos) !== 0n).map(v => v.currency))];
  const original = currencies.length === 1;
  const currency: AdminCurrency = original ? currencies[0]! : "USD";
  const amount = (rows: AdminAmount[]) => original ? rows.filter(v => v.currency === currency).reduce((sum, v) => sum + BigInt(v.amount_picos), 0n).toString() : adminUsdTotal(rows);
  const c = amount(current), p = amount(previous);
  return { basis: original ? "ORIGINAL" as const : "USD" as const, currency, current: c, previous: p, change: adminRelativeChange(c, p) };
}
export function adminSummaryComparison(current: AdminSummary, previous: AdminSummary) {
  return { requests: adminRelativeChange(current.requests.total, previous.requests.total),
    tokens: adminRelativeChange(adminQuantity(current.usage.total).value, adminQuantity(previous.usage.total).value),
    success: adminSuccessChange(current.success_rate, previous.success_rate),
    money: Object.fromEntries(ADMIN_MONEY_METRICS.map(metric => [metric, adminMoneyComparison(current.money[metric], previous.money[metric])])) as Record<AdminMoneyMetric, ReturnType<typeof adminMoneyComparison>> };
}
export function adminMoneyValues(amounts: AdminAmount[], perModel = false) {
  return amounts.map(value => ({ currency: value.currency,
    text: (perModel ? formatPicoAmountString : formatAggregatePicoAmount)(value.amount_picos, value.currency)!,
    usd: (perModel ? formatPicoAmountString : formatAggregatePicoAmount)(value.usd_amount_picos, "USD")! }));
}
/** TPS is computed in hundredths with integers, including wide token totals. */
export function adminRateText(rate: AdminRate): string | null {
  const interval = BigInt(rate.interval_ms);
  if (BigInt(rate.valid_samples) === 0n || interval === 0n) return null;
  const hundredths = (BigInt(rate.output_tokens) * 100_000n * 2n + interval) / (2n * interval);
  return `${hundredths / 100n}${hundredths % 100n ? `.${String(hundredths % 100n).padStart(2, "0").replace(/0+$/, "")}` : ""} tok/s`;
}
export function adminMeanSeconds(value: AdminRatio | null): string | null {
  const text = value ? formatSeconds(value.numerator, value.denominator) : null;
  return text === null ? null : `${text} s`;
}
export function adminQuantileText(value: AdminQuantile | null): string | null {
  if (!value) return null;
  const lower = formatSeconds(value.lower_ms);
  return value.upper_ms === null ? `≥${lower} s` : `${lower}–${formatSeconds(value.upper_ms)} s`;
}
export interface AdminChartLine { key: string; metric: string; currency?: AdminCurrency; color: string; values: (number | null)[]; exact: { value: string | null; original_picos?: string; usd_picos?: string }[] }
const colors = ["#111827", "#4b5563", "#6b7280", "#9ca3af", "#71717a", "#a1a1aa"];
export function adminTrendLines(points: AdminTrendPoint[], kind: "request" | "token" | "money"): AdminChartLine[] {
  if (kind === "money") {
    return ADMIN_MONEY_METRICS.flatMap((metric, index) => (["USD", "CNY"] as const).flatMap((currency, currencyIndex) => {
      if (!points.some(point => point.summary.money[metric].some(row => row.currency === currency && (BigInt(row.amount_picos) !== 0n || BigInt(row.usd_amount_picos) !== 0n)))) return [];
      const exact = points.map(point => {
        const rows = point.summary.money[metric].filter(row => row.currency === currency);
        const original_picos = rows.reduce((sum, row) => sum + BigInt(row.amount_picos), 0n).toString();
        const usd_picos = adminUsdTotal(rows);
        return { value: usd_picos, original_picos, usd_picos };
      });
      return [{ key: `${metric}:${currency}`, metric, currency, color: colors[index * 2 + currencyIndex]!, values: exact.map(v => Number(v.usd_picos) / 1e12), exact }];
    }));
  }
  const metrics = kind === "request" ? ["total", "success", "error", "cancelled"] as const : ["total", "input", "output"] as const;
  return metrics.map((metric, index) => {
    const exact = points.map(point => ({ value: kind === "request" ? point.summary.requests[metric as keyof AdminSummary["requests"]] : adminQuantity(point.summary.usage[metric as "total" | "input" | "output"]).value }));
    return { key: `${kind}:${metric}`, metric, color: colors[index]!, values: exact.map(v => v.value === null ? null : Number(v.value)), exact };
  });
}
