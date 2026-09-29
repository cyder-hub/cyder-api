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
  return value.wallet_debit_known === null ? null : `${value.wallet_currency} ${value.wallet_debit_known}`;
}

/** Numbers are only for chart geometry; exact values stay in the tooltip. */
export function selfTrendSeries(page: SelfHomeStatistics, metric: SelfTrendMetric): (number | null)[] {
  if (page.projection.mode === "BUILDING") return page.trend.map(() => null);
  return page.trend.map(({ totals }) => {
    const knownTokens = metric === "TOKENS" ? knownTokenTotal(totals) : null;
    const value = metric === "REQUESTS" ? totals.request_count
      : metric === "TOKENS" ? knownTokens === null ? null : Number(knownTokens)
        : totals.wallet_debit_known === null ? null : Number(totals.wallet_debit_known);
    return value === null || !Number.isFinite(value) ? null : value;
  });
}
