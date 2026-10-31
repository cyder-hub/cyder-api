import type { OperationsOutputRate } from "../services/types/operationsStatistics";
import { formatIntegerString } from "./exactAmounts.ts";
import { defaultAdminQuery, encodeAdminQuery, parseAdminQuery } from "../composables/adminStatisticsQuery.ts";
import type { AdminCustomTime } from "../services/types/adminStatistics";
import type { StatisticsRange } from "../services/types/statistics";
import { statisticsTimestamp } from "../pages/account-statistics/statisticsPresentation.ts";

/** Exact second boundaries plus their explicit configured-zone offsets retain DST identity. */
export function adminTimeForRange(range:StatisticsRange,timezone:string):AdminCustomTime {
  const local=(ms:number)=>statisticsTimestamp(ms,timezone).replace(" ","T");
  const start=local(range.start_ms),end=local(range.end_ms);
  return {kind:"CUSTOM",start_local:start,end_local:end,
    start_offset_seconds:(Date.parse(start+"Z")-range.start_ms)/1000,
    end_offset_seconds:(Date.parse(end+"Z")-range.end_ms)/1000};
}
/** Old absolute URLs are retired. Only a valid committed native custom scope can return. */
export function statisticsBacklinkQuery(value:unknown):Record<string,string>|null {
  if(typeof value!=="string"||value.length>8192)return null;
  const parsed=parseAdminQuery(value);
  return parsed.time.kind==="CUSTOM"?encodeAdminQuery(parsed):null;
}
export function providerRuntimeRange(snapshot:{generated_at:number;window:"15m"|"1h"|"6h"|"24h"}):StatisticsRange {
  const duration={"15m":900000,"1h":3600000,"6h":21600000,"24h":86400000}[snapshot.window],end=Math.floor(snapshot.generated_at/1000)*1000;
  return {start_ms:Math.max(0,end-duration),end_ms:end};
}
export function providerRuntimeStatisticsQuery(snapshot:{generated_at:number;window:"15m"|"1h"|"6h"|"24h"},providerId:string,timezone:string):URLSearchParams {
  return new URLSearchParams(encodeAdminQuery({...defaultAdminQuery(),time:adminTimeForRange(providerRuntimeRange(snapshot),timezone),view:"COMPONENT",grouping:"PHYSICAL",order:"COST",filters:{provider_id:providerId}}));
}
export function providerRuntimeRecordsQuery(snapshot:{generated_at:number;window:"15m"|"1h"|"6h"|"24h"},providerId:string,timezone:string):Record<string,string> {
  const range=providerRuntimeRange(snapshot);
  return {received_at_from:String(range.start_ms),received_at_to:String(range.end_ms),provider_id:providerId,view:"COMPONENT",grouping:"PHYSICAL",money_metric:"COST",statistics_scope:providerRuntimeStatisticsQuery(snapshot,providerId,timezone).toString()};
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

/** Display saved aggregate ratio; never average row rates or hide a small valid rate as zero. */
export function outputRateText(rate: OperationsOutputRate, locale?: string): string | null {
  const ratio = rate.tokens_per_second;
  if (BigInt(rate.valid_samples) <= 0n || !ratio || BigInt(ratio.numerator) <= 0n || BigInt(ratio.denominator) <= 0n) return null;
  const value = exactRatio(ratio.numerator, ratio.denominator, 2, locale)?.replace(/([.,]\d*?[1-9])0+$/, "$1").replace(/[.,]0+$/, "") ?? null;
  return BigInt(ratio.numerator) * 100n < BigInt(ratio.denominator) ? `<${exactRatio("1", "100", 2, locale)}` : value;
}
