import { formatRatioPercent, formatAggregateDecimalAmount } from "../../utils/exactAmounts.ts";
import type { SelfHomeStatistics, SelfHomeTotals } from "@/services/types/self";

export type SelfTrendMetric = "REQUESTS" | "TOKENS" | "WALLET";

export const BASE_KINDS = ["aggregate", "openai", "anthropic", "gemini"] as const;
export type BaseKind = typeof BASE_KINDS[number];

export function selfBaseUrls(configuredOrigin: string | null, locationOrigin: string):
  Array<{ kind: BaseKind; url: string }> {
  const validOrigin = (candidate: string): string | null => {
    try {
      const url = new URL(candidate);
      return ["http:", "https:"].includes(url.protocol) ? url.origin : null;
    } catch { return null; }
  };
  const origin = validOrigin(configuredOrigin ?? "") ?? validOrigin(locationOrigin);
  if (!origin) return [];
  return BASE_KINDS.map((kind) => ({
    kind,
    url: `${origin}/ai${kind === "aggregate" ? "" : `/${kind}`}`,
  }));
}

export function knownTokenTotal(value: SelfHomeTotals): string | null {
  if (value.input_tokens_known === null && value.output_tokens_known === null) return null;
  return (BigInt(value.input_tokens_known ?? "0") + BigInt(value.output_tokens_known ?? "0")).toString();
}

export function tokenEvidenceIncomplete(value: SelfHomeTotals): boolean {
  return value.input_tokens_known === null || value.output_tokens_known === null
    || value.input_tokens_unknown_samples > 0 || value.output_tokens_unknown_samples > 0;
}

export function walletText(value: SelfHomeTotals): string | null {
  return value.wallet_debit_known === null ? null : formatAggregateDecimalAmount(value.wallet_debit_known, value.wallet_currency);
}

/** Numbers are only for chart geometry; exact values stay in the tooltip. */
export function selfTrendSeries(page: SelfHomeStatistics, metric: SelfTrendMetric): (number | null)[] {
  return page.trend.map(({ totals }) => {
    const knownTokens = metric === "TOKENS" ? knownTokenTotal(totals) : null;
    const value = metric === "REQUESTS" ? totals.request_count
      : metric === "TOKENS" ? knownTokens === null ? null : Number(knownTokens)
        : totals.wallet_debit_known === null ? null : Number(totals.wallet_debit_known);
    return value === null || !Number.isFinite(value) ? null : value;
  });
}

export type HomeUsageKey = "requests" | "input" | "output" | "money";

function comparisonValue(totals: SelfHomeTotals, key: HomeUsageKey): string | null {
  if (key === "requests") return String(totals.request_count);
  if (key === "input" || key === "output") {
    return totals[`${key}_tokens_unknown_samples`] === 0 ? totals[`${key}_tokens_known`] : null;
  }
  if (!totals.wallet_debit_complete || totals.wallet_debit_known === null || !/^\d+(?:\.\d{1,12})?$/.test(totals.wallet_debit_known)) return null;
  const [whole, fraction = ""] = totals.wallet_debit_known.split(".");
  return (BigInt(whole!) * 1_000_000_000_000n + BigInt(fraction.padEnd(12, "0"))).toString();
}

/** Compare exact complete facts; zero baselines have no fabricated percentage. */
export function homeUsageChange(current: SelfHomeTotals, previous: SelfHomeTotals | null, key: HomeUsageKey): string | null {
  if (!previous || key === "money" && current.wallet_currency !== previous.wallet_currency) return null;
  const a = comparisonValue(current, key), b = comparisonValue(previous, key);
  if (a === null || b === null || !/^\d+$/.test(a) || !/^\d+$/.test(b)) return null;
  const baseline = BigInt(b), change = BigInt(a) - baseline;
  if (baseline === 0n) return change === 0n ? "0.00%" : "NEW";
  const percent = formatRatioPercent((change < 0n ? -change : change).toString(), b, 2)!;
  return `${change < 0n ? "−" : change > 0n ? "+" : ""}${percent}`;
}
