import type { AdminSummary } from "../../../services/types/adminStatistics.ts";
import { adminQuantity } from "../../../utils/adminStatisticsPresentation.ts";
import { formatRatioPercent } from "../../../utils/exactAmounts.ts";
type HomeTokenKey="total"|"input"|"output"|"uncached_input"|"cache_read_input"|"cache_write_input";
export interface HomeMetricRow {key:string;label:`adminStatistics.tokens.${HomeTokenKey}`|"adminStatistics.requests.total"|"adminStatistics.successRate"|"adminStatistics.cacheRatio";value:string|null;tokens?:boolean;partial?:boolean;textKey?:"adminStatistics.noRequests"|"adminStatistics.unknown"}
export function buildHomeMetrics(summary:AdminSummary,lifetime=false):HomeMetricRow[] {
  const token=(key:"total"|"input"|"output"|"uncached_input"|"cache_read_input"|"cache_write_input"):HomeMetricRow=>{
    const quantity=adminQuantity(summary.usage[key]);
    return {key,label:`adminStatistics.tokens.${key}`,value:quantity.value,tokens:true,partial:quantity.partial};
  };
  const cache=summary.usage.cache_ratio;
  const rows:HomeMetricRow[]=[{key:"requests",label:"adminStatistics.requests.total",value:summary.requests.total}];
  if(!lifetime)rows.push({key:"success",label:"adminStatistics.successRate",value:summary.success_rate ? formatRatioPercent(summary.success_rate.numerator,summary.success_rate.denominator) : null,textKey:BigInt(summary.requests.total)===0n ? "adminStatistics.noRequests" : "adminStatistics.unknown"});
  rows.push(token("total"),token("input"),token("output"));
  if(!lifetime)rows.push(token("uncached_input"),token("cache_read_input"),token("cache_write_input"));
  if(BigInt(cache.valid_samples)>0n&&BigInt(cache.total_input_tokens)>0n)rows.push({key:"cacheRatio",label:"adminStatistics.cacheRatio",value:formatRatioPercent(cache.read_tokens,cache.total_input_tokens)});
  return rows;
}
