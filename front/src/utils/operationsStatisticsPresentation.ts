import type { OperationsChange, OperationsModelRow, OperationsQualityQuantile, OperationsStatisticsPage } from "../services/types/operationsStatistics";
import { formatIntegerString, formatRequestCount, formatTokenCount, formatAggregatePicoAmount, formatRatioPercent, formatSeconds } from "./exactAmounts.ts";
import { decodeStatisticsSelection, encodeStatisticsSelection } from "../composables/statisticsQueryState.ts";

const FILTER_URL_FIELDS = [
  ["provider_id", "st_provider", "provider_id"], ["physical_model_id", "st_model", "model_id"],
  ["primary_model_id", "st_primary", "primary_model_id"], ["logical_model_id", "st_logical", "logical_model_id"],
  ["user_id", "st_user", "user_id"], ["api_key_id", "st_api_key", "api_key_id"],
  ["channel_api", "st_channel_api", "api_id"], ["protocol", "st_protocol", "downstream_protocol"],
  ["operation", "st_operation", "operation"], ["status", "st_status", "status"],
  ["response_mode", "st_response_mode", "response_mode"], ["source", "st_source", "source"],
  ["failure_category", "st_failure", "failure_category"],
] as const;

/** Freeze the observed absolute range when moving between operator pages. */
export function absoluteStatisticsQuery(page: Pick<OperationsStatisticsPage, "current" | "filters" | "view" | "grouping" | "metric" | "models" | "include_usage_details">): URLSearchParams {
  const query = new URLSearchParams({
    st_time: "ABSOLUTE", st_from_ms: String(page.current.range.start_ms), st_to_ms: String(page.current.range.end_ms),
    st_view: page.view, st_grouping: page.grouping, st_metric: page.metric,
    st_order: page.models.order, st_limit: String(page.models.limit), st_offset: String(page.models.offset),
  });
  if (page.include_usage_details) query.set("st_usage_details", "true");
  for (const [field, name] of FILTER_URL_FIELDS) {
    const value = page.filters[field];
    if (value != null) query.set(name, value);
  }
  return query;
}

export function recordDrilldownQuery(page: OperationsStatisticsPage, group?: OperationsModelRow["group"]): URLSearchParams {
  const query = new URLSearchParams({
    received_at_from: String(page.current.range.start_ms), received_at_to: String(page.current.range.end_ms),
    view: page.view, grouping: page.grouping, money_metric: page.metric,
  });
  for (const [field, , name] of FILTER_URL_FIELDS) {
    const value = page.filters[field];
    if (value != null) query.set(name, value);
  }
  if (group) {
    query.set("group_kind", group.kind);
    if (group.id != null) query.set("group_id", group.id);
  }
  query.set("statistics_scope", absoluteStatisticsQuery(page).toString());
  return query;
}

/** Accept only a closed statistics scope; the destination is always the statistics route. */
export function statisticsBacklinkQuery(value:unknown):Record<string,string>|null {
  if(typeof value!=="string" || value.length>8192) return null;
  const selection=decodeStatisticsSelection(value,"USAGE");
  if(selection.time.kind!=="ABSOLUTE") return null;
  return Object.fromEntries(encodeStatisticsSelection(selection,"USAGE"));
}

export function providerRuntimeStatisticsQuery(snapshot:{generated_at:number;window:"15m"|"1h"|"6h"|"24h"},providerId:string):URLSearchParams {
  const duration={"15m":900000,"1h":3600000,"6h":21600000,"24h":86400000}[snapshot.window];
  return absoluteStatisticsQuery({current:{range:{start_ms:Math.max(0,snapshot.generated_at-duration),end_ms:snapshot.generated_at}} as OperationsStatisticsPage['current'],
    include_usage_details:false,filters:{provider_id:providerId},view:"COMPONENT",grouping:"PHYSICAL",metric:"COST",models:{order:"REQUESTS",limit:50,offset:0} as OperationsStatisticsPage['models']});
}

export function exactRatio(numerator: string, denominator: string, digits = 2, locale?: string): string | null {
  if (!/^\d+$/.test(numerator) || !/^\d+$/.test(denominator) || BigInt(denominator) === 0n || !Number.isInteger(digits) || digits < 0 || digits > 3) return null;
  const scale = 10n ** BigInt(digits);
  const d = BigInt(denominator);
  const rounded = (BigInt(numerator) * scale * 2n + d) / (d * 2n);
  const whole = formatIntegerString((rounded / scale).toString(), locale)!;
  if (!digits) return whole;
  const fraction = (rounded % scale).toString().padStart(digits, "0");
  const decimal = new Intl.NumberFormat(locale).formatToParts(1.1).find(p => p.type === "decimal")?.value ?? ".";
  return `${whole}${decimal}${fraction}`;
}

export function comparisonText(change: OperationsChange, kind: "count" | "tokens" | "money", locale?: string): { absolute: string | null; percent: string | null; unavailable: OperationsChange["unavailable"] } {
  // An incomplete comparison cannot manufacture a business delta from lower bounds.
  if (change.unavailable != null && change.unavailable !== "ZERO_BASELINE") return { absolute: null, percent: null, unavailable: change.unavailable };
  const value = change.absolute;
  const magnitude = value ? (kind === "money" ? formatAggregatePicoAmount(value.magnitude, "USD") : (kind === "tokens" ? formatTokenCount : formatRequestCount)(value.magnitude, locale)) : null;
  const absolute = value && magnitude ? `${value.negative ? "−" : "+"}${magnitude}` : null;
  const relative = change.relative;
  const percent = relative ? formatRatioPercent(relative.change.magnitude, relative.baseline, 2) : null;
  return { absolute, percent: percent && relative ? `${relative.change.negative ? "−" : "+"}${percent}` : null, unavailable: change.unavailable };
}

export function quantileRange(quantile: OperationsQualityQuantile | null, _locale?: string): { text: string; unstable: boolean; overflow: boolean } | null {
  if (!quantile) return null;
  const lower = formatSeconds(quantile.lower_ms)!;
  const upper = quantile.upper_ms == null ? null : formatSeconds(quantile.upper_ms);
  return { text: quantile.overflow || upper == null ? `≥ ${lower} s` : `≈ ${lower}–${upper} s`, unstable: quantile.unstable, overflow: quantile.overflow };
}

/** Display saved aggregate ratio; never average row rates or hide a small valid rate as zero. */
export function outputRateText(rate: import("../services/types/operationsStatistics").OperationsOutputRate, locale?: string): string | null {
  const ratio = rate.tokens_per_second;
  if (BigInt(rate.valid_samples) <= 0n || !ratio || BigInt(ratio.numerator) <= 0n || BigInt(ratio.denominator) <= 0n) return null;
  const value = exactRatio(ratio.numerator, ratio.denominator, 2, locale)?.replace(/([.,]\d*?[1-9])0+$/, "$1").replace(/[.,]0+$/, "") ?? null;
  return BigInt(ratio.numerator) * 100n < BigInt(ratio.denominator) ? `<${exactRatio("1", "100", 2, locale)}` : value;
}
