import { formatAggregatePicoAmount, formatPicoAmountString, formatRatioPercent } from "../utils/exactAmounts.ts";
import type { SelfStatisticsCacheRatio, SelfStatisticsTokenValue, SelfStatisticsTotalTokenValue, SelfStatisticsWallet } from "../services/types/selfStatistics.ts";

export function personalTokenValue(value: SelfStatisticsTokenValue | SelfStatisticsTotalTokenValue, requests: string, complete: boolean) {
  const known = complete && (BigInt(requests) === 0n || BigInt(value.known_samples) > 0n);
  return { value: known ? value.known_sum : null,
    partial: known && (BigInt(value.unknown_samples) > 0n || "partial_samples" in value && BigInt(value.partial_samples) > 0n) };
}
export function personalWalletText(wallet: SelfStatisticsWallet, complete: boolean, unknown: string, aggregate = true, withCurrency = true): string {
  const amount = personalWalletValue(wallet, complete);
  if (amount === null) return `${withCurrency ? `${wallet.currency} ` : ""}${unknown}`;
  return (aggregate ? formatAggregatePicoAmount : formatPicoAmountString)(amount, withCurrency ? wallet.currency : undefined)!;
}
/** Posted amounts remain facts even when pricing or settlement coverage is partial. */
export function personalWalletValue(wallet: SelfStatisticsWallet, complete: boolean): string | null {
  return !complete || wallet.state === "UNKNOWN" ? null : wallet.complete_debit_picos ?? wallet.known_debit_picos;
}
export function personalCacheRatio(value: SelfStatisticsCacheRatio, complete: boolean): string | null {
  return complete && BigInt(value.valid_samples) > 0n && BigInt(value.total_input_tokens) > 0n
    ? formatRatioPercent(value.read_tokens, value.total_input_tokens, 1) : null;
}
export function personalSuccessRate(success: string, requests: string, complete: boolean): string | null {
  return complete && BigInt(requests) > 0n ? formatRatioPercent(success, requests, 2) : null;
}
