<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import * as dashboardService from "@/services/dashboard";
import * as costAnalysisService from "@/services/costAnalysis";
import { getApiKeyList } from "@/services/apiKeys";
import type { ApiKeyItem, CostAnalysisQueryResponse, UsageStatsPeriod } from "@/services/types";
import { buildEmptyUsageAggregate } from "@/services/types";

type Period = "today" | "yesterday" | "last7" | "last30" | "month" | "previousMonth";
interface Range { start: Date; end: Date; interval: "hour" | "day"; }
interface Bucket { time: number; label: string; success: number; error: number; input: number; cache: number; output: number; }

const { t, locale } = useI18n();
const period = ref<Period>("today");
const apiKeyId = ref("ALL");
const apiKeys = ref<ApiKeyItem[]>([]);
const usagePeriods = ref<UsageStatsPeriod[]>([]);
const usdCost = ref<CostAnalysisQueryResponse | null>(null);
const cnyCost = ref<CostAnalysisQueryResponse | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);

function startOfDay(value: Date): Date { const result = new Date(value); result.setHours(0, 0, 0, 0); return result; }
function periodRange(value: Period): Range {
  const now = new Date();
  if (value === "today") return { start: startOfDay(now), end: now, interval: "hour" };
  if (value === "yesterday") { const end = startOfDay(now); const start = new Date(end); start.setDate(start.getDate() - 1); return { start, end, interval: "hour" }; }
  if (value === "month") return { start: new Date(now.getFullYear(), now.getMonth(), 1), end: now, interval: "day" };
  if (value === "previousMonth") return { start: new Date(now.getFullYear(), now.getMonth() - 1, 1), end: new Date(now.getFullYear(), now.getMonth(), 1), interval: "day" };
  const start = startOfDay(now); start.setDate(start.getDate() - (value === "last7" ? 6 : 29));
  return { start, end: now, interval: "day" };
}
function emptyBucket(time: number, interval: Range["interval"]): Bucket {
  const date = new Date(time);
  return { time, label: new Intl.DateTimeFormat(locale.value, interval === "hour" ? { hour: "2-digit", minute: "2-digit" } : { month: "2-digit", day: "2-digit" }).format(date), success: 0, error: 0, input: 0, cache: 0, output: 0 };
}
function bucketStart(time: number, interval: Range["interval"]): number {
  const date = new Date(time);
  if (interval === "hour") date.setMinutes(0, 0, 0); else date.setHours(0, 0, 0, 0);
  return date.getTime();
}
const range = computed(() => periodRange(period.value));
const buckets = computed(() => {
  const values = new Map<number, Bucket>();
  const cursor = new Date(bucketStart(range.value.start.getTime(), range.value.interval));
  const end = range.value.end.getTime();
  while (cursor.getTime() < end) {
    values.set(cursor.getTime(), emptyBucket(cursor.getTime(), range.value.interval));
    range.value.interval === "hour" ? cursor.setHours(cursor.getHours() + 1) : cursor.setDate(cursor.getDate() + 1);
  }
  for (const periodRow of usagePeriods.value) {
    const key = bucketStart(periodRow.time, range.value.interval);
    const row = values.get(key) ?? emptyBucket(key, range.value.interval);
    for (const item of periodRow.data) {
      row.success += item.success_count;
      row.error += item.error_count;
      row.input += item.usage.token_uncached_input.known_sum;
      row.cache += item.usage.token_cache_read.known_sum;
      row.output += item.usage.token_output.known_sum;
    }
    values.set(key, row);
  }
  return [...values.values()].sort((a, b) => a.time - b.time);
});
const usageEvidence = computed(() => {
  const result = buildEmptyUsageAggregate();
  for (const periodRow of usagePeriods.value) for (const item of periodRow.data) {
    for (const meter of ["token_uncached_input", "token_cache_write", "token_cache_read", "token_output", "request_count", "image_input_count", "image_output_count", "reasoning_output_tokens", "image_input_tokens", "image_output_tokens"] as const) {
      result[meter].known_sum += item.usage[meter].known_sum;
      result[meter].known_count += item.usage[meter].known_count;
    }
    result.usage_fact_count += item.usage.usage_fact_count;
    result.usage_complete_count += item.usage.usage_complete_count;
    result.usage_partial_count += item.usage.usage_partial_count;
    result.usage_non_final_count += item.usage.usage_non_final_count;
    result.token_usage_gap_count += item.usage.token_usage_gap_count;
    result.known_input_token_lower_bound += item.usage.known_input_token_lower_bound;
    result.known_token_lower_bound += item.usage.known_token_lower_bound;
  }
  return result;
});
const cacheRate = computed(() => usageEvidence.value.known_input_token_lower_bound > 0
  ? usageEvidence.value.token_cache_read.known_sum / usageEvidence.value.known_input_token_lower_bound
  : null);
const requestCount = computed(() => buckets.value.reduce((sum, item) => sum + item.success + item.error, 0));
const spend = computed(() => [
  { currency: "USD", micros: usdCost.value === null ? null : (usdCost.value.money?.known_cost_micros ?? 0) },
  { currency: "CNY", micros: cnyCost.value === null ? null : (cnyCost.value.money?.known_cost_micros ?? 0) },
]);
const usageEvidenceRows = computed(() => [
  { key: "input", aggregate: usageEvidence.value.token_uncached_input },
  { key: "cacheWrite", aggregate: usageEvidence.value.token_cache_write },
  { key: "cacheRead", aggregate: usageEvidence.value.token_cache_read },
  { key: "output", aggregate: usageEvidence.value.token_output },
  { key: "requestMeter", aggregate: usageEvidence.value.request_count },
  { key: "imageInputCount", aggregate: usageEvidence.value.image_input_count },
  { key: "imageOutputCount", aggregate: usageEvidence.value.image_output_count },
  { key: "reasoningOutput", aggregate: usageEvidence.value.reasoning_output_tokens },
  { key: "imageInputTokens", aggregate: usageEvidence.value.image_input_tokens },
  { key: "imageOutputTokens", aggregate: usageEvidence.value.image_output_tokens },
].filter((item) => item.aggregate.known_count > 0));
const integerFormatter = computed(() => new Intl.NumberFormat(locale.value, { maximumFractionDigits: 0 }));
const moneyFormatter = computed(() => new Intl.NumberFormat(locale.value, { minimumFractionDigits: 2, maximumFractionDigits: 6 }));
const formatSpend = (micros: number | null) => micros == null ? t("common.notAvailable") : moneyFormatter.value.format(micros / 1_000_000);
interface TooltipItem {
  axisValueLabel?: unknown;
  marker?: unknown;
  seriesName?: unknown;
  value?: unknown;
}
const tooltipFormatter = (
  params: unknown,
  formatValue: (value: number) => string,
): string => {
  const items = (Array.isArray(params) ? params : [params])
    .filter((item): item is TooltipItem => Boolean(item) && typeof item === "object")
    .map((item) => ({ ...item, numericValue: typeof item.value === "number" ? item.value : Number(item.value) }))
    .filter((item) => Number.isFinite(item.numericValue) && item.numericValue > 0);
  if (!items.length) return "";
  const title = typeof items[0]?.axisValueLabel === "string" ? items[0].axisValueLabel : "";
  const content = [
    title ? `<div style="margin-bottom:6px;font-weight:600">${title}</div>` : "",
    ...items.map((item) => `${typeof item.marker === "string" ? item.marker : ""}${String(item.seriesName ?? "")}<span style="float:right;margin-left:20px;font-weight:600">${formatValue(item.numericValue)}</span>`),
  ].filter(Boolean).join("<br/>");
  return `<div style="min-width:120px;border-radius:6px;background:rgba(17,24,39,.94);padding:9px 11px;color:#f9fafb;box-shadow:0 8px 24px rgba(15,23,42,.16)">${content}</div>`;
};
const baseOption = (
  series: EChartsOption["series"],
  formatValue: (value: number) => string = (value) => integerFormatter.value.format(value),
): EChartsOption => ({
  animationDuration: 250,
  color: ["#111827", "#94a3b8", "#d1d5db"],
  tooltip: {
    trigger: "axis",
    appendToBody: true,
    borderWidth: 0,
    backgroundColor: "transparent",
    padding: 0,
    extraCssText: "border:0;box-shadow:none;",
    textStyle: { fontSize: 12 },
    axisPointer: { type: "shadow", shadowStyle: { color: "rgba(148, 163, 184, 0.10)" } },
    formatter: (params: unknown) => tooltipFormatter(params, formatValue),
  },
  legend: { top: 0, right: 8, icon: "roundRect", itemWidth: 8, itemHeight: 8, textStyle: { color: "#6b7280", fontSize: 11 } },
  grid: { left: 8, right: 12, top: 38, bottom: 20, containLabel: true },
  xAxis: {
    type: "category",
    data: buckets.value.map((item) => item.label),
    axisTick: { show: false },
    axisLine: { show: false },
    axisLabel: { color: "#9ca3af", fontSize: 10, hideOverlap: true },
  },
  yAxis: {
    type: "value",
    min: 0,
    axisTick: { show: false },
    axisLine: { show: false },
    axisLabel: { color: "#9ca3af", fontSize: 10 },
    splitLine: { lineStyle: { color: "#eef0f3", type: "dashed" } },
  },
  series,
});
const requestOption = computed(() => baseOption([
  { name: t("dashboard.period.success"), type: "bar", stack: "requests", barMaxWidth: 28, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: buckets.value.map((item) => item.success) },
  { name: t("dashboard.period.failed"), type: "bar", stack: "requests", barMaxWidth: 28, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: buckets.value.map((item) => item.error) },
]));
const tokenOption = computed(() => baseOption([
  { name: t("dashboard.period.input"), type: "bar", stack: "tokens", barMaxWidth: 28, data: buckets.value.map((item) => item.input) },
  { name: t("dashboard.period.cacheRead"), type: "bar", stack: "tokens", barMaxWidth: 28, data: buckets.value.map((item) => item.cache) },
  { name: t("dashboard.period.output"), type: "bar", stack: "tokens", barMaxWidth: 28, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: buckets.value.map((item) => item.output) },
]));
function costSeries(response: CostAnalysisQueryResponse | null) {
  const map = new Map(response?.trend.map((item) => [bucketStart(item.bucket.bucket_start_ms, range.value.interval), (item.known_cost_micros ?? 0) / 1_000_000]) ?? []);
  return buckets.value.map((item) => map.get(item.time) ?? 0);
}
const costOption = computed(() => baseOption([
  { name: "USD", type: "bar", barMaxWidth: 22, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: costSeries(usdCost.value) },
  { name: "CNY", type: "bar", barMaxWidth: 22, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: costSeries(cnyCost.value) },
], (value) => moneyFormatter.value.format(value)));

async function load(): Promise<void> {
  loading.value = true; error.value = null;
  const selectedApiKey = apiKeyId.value === "ALL" ? undefined : Number(apiKeyId.value);
  const params = new URLSearchParams({ interval: range.value.interval, start_time: String(range.value.start.getTime()), end_time: String(range.value.end.getTime()), group_by: "api_key", metric: "request_count", top_n: "10", include_others: "true" });
  if (selectedApiKey) params.set("api_key_id", String(selectedApiKey));
  const scope = (currency: "USD" | "CNY") => ({ scope: { range: { start_time: range.value.start.getTime(), end_time: range.value.end.getTime() }, timezone: Intl.DateTimeFormat().resolvedOptions().timeZone, filters: { api_key_id: selectedApiKey, currency_code: currency } }, interval: range.value.interval.toUpperCase() as "HOUR" | "DAY", top_n: 5 as const });
  const results = await Promise.allSettled([dashboardService.getUsageStats(params), costAnalysisService.queryCostAnalysis(scope("USD")), costAnalysisService.queryCostAnalysis(scope("CNY"))]);
  usagePeriods.value = results[0].status === "fulfilled" ? results[0].value : [];
  usdCost.value = results[1].status === "fulfilled" ? results[1].value : null;
  cnyCost.value = results[2].status === "fulfilled" ? results[2].value : null;
  if (results.every((result) => result.status === "rejected")) error.value = t("dashboard.period.loadFailed");
  loading.value = false;
}
watch([period, apiKeyId], () => void load());
onMounted(async () => { try { apiKeys.value = await getApiKeyList(); } catch { apiKeys.value = []; } await load(); });
</script>

<template>
  <section id="cost" class="space-y-4">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div class="flex flex-wrap gap-2">
        <Select v-model="period"><SelectTrigger class="w-40"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="value in ['today','yesterday','last7','last30','month','previousMonth']" :key="value" :value="value">{{ t(`dashboard.period.ranges.${value}`) }}</SelectItem></SelectContent></Select>
        <Select v-model="apiKeyId"><SelectTrigger class="w-56"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("dashboard.period.allApiKeys") }}</SelectItem><SelectItem v-for="key in apiKeys" :key="key.id" :value="String(key.id)">{{ key.name }}</SelectItem></SelectContent></Select>
      </div>
      <p v-if="error" class="text-xs text-destructive">{{ error }}</p>
    </div>
    <div class="grid gap-x-8 gap-y-3 border-y border-border py-4 sm:grid-cols-2 lg:grid-cols-3">
      <div>
        <p class="text-xs text-muted-foreground">{{ t("dashboard.period.requests") }}</p>
        <p class="mt-1 text-xl font-semibold tabular-nums">{{ integerFormatter.format(requestCount) }}</p>
      </div>
      <div>
        <p class="text-xs text-muted-foreground">{{ t("dashboard.period.cost") }}</p>
        <div class="mt-1 flex flex-wrap gap-x-4 gap-y-1 font-mono text-sm font-semibold">
          <span v-for="item in spend" :key="item.currency">{{ item.currency }} {{ formatSpend(item.micros) }}</span>
        </div>
      </div>
      <div>
        <p class="text-xs text-muted-foreground">{{ t("dashboard.period.cacheRate") }}</p>
        <p class="mt-1 text-xl font-semibold tabular-nums">{{ cacheRate == null ? t("common.notAvailable") : `${(cacheRate * 100).toFixed(1)}%` }}</p>
      </div>
    </div>
    <div class="grid items-start gap-x-6 gap-y-5 xl:grid-cols-3" :class="loading && 'opacity-60'">
      <section class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.cost") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :style="{ height: '100%', width: '100%' }" :option="costOption" /></div></section>
      <section class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.requests") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :style="{ height: '100%', width: '100%' }" :option="requestOption" /></div></section>
      <section class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.tokens") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :style="{ height: '100%', width: '100%' }" :option="tokenOption" /></div></section>
    </div>
    <section v-if="usageEvidence.usage_fact_count" class="space-y-3 border-t border-border pt-4">
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="mr-auto text-sm font-semibold">{{ t("dashboard.period.evidence") }}</h2>
        <Badge variant="outline">{{ t("dashboard.period.evidenceCount", { count: integerFormatter.format(usageEvidence.usage_fact_count) }) }}</Badge>
        <Badge variant="outline">{{ t("dashboard.period.complete") }} {{ integerFormatter.format(usageEvidence.usage_complete_count) }}</Badge>
        <Badge v-if="usageEvidence.usage_partial_count" variant="outline">{{ t("dashboard.period.partial") }} {{ integerFormatter.format(usageEvidence.usage_partial_count) }}</Badge>
        <Badge v-if="usageEvidence.token_usage_gap_count" variant="outline">{{ t("dashboard.period.gaps") }} {{ integerFormatter.format(usageEvidence.token_usage_gap_count) }}</Badge>
      </div>
      <div class="overflow-x-auto">
        <Table>
          <TableHeader>
            <TableRow class="hover:bg-transparent">
              <TableHead>{{ t("dashboard.period.meter") }}</TableHead>
              <TableHead class="text-right">{{ t("dashboard.period.knownUsage") }}</TableHead>
              <TableHead class="text-right">{{ t("dashboard.period.coverage") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="item in usageEvidenceRows" :key="item.key">
              <TableCell class="font-medium">{{ t(`dashboard.period.${item.key}`) }}</TableCell>
              <TableCell class="text-right font-mono tabular-nums">{{ integerFormatter.format(item.aggregate.known_sum) }}</TableCell>
              <TableCell class="text-right text-muted-foreground">{{ t("dashboard.period.coverageValue", { known: integerFormatter.format(item.aggregate.known_count), total: integerFormatter.format(usageEvidence.usage_fact_count) }) }}</TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
      <p v-if="usageEvidence.usage_partial_count || usageEvidence.token_usage_gap_count" class="text-xs text-muted-foreground">{{ t("dashboard.period.observedCacheRate") }}</p>
    </section>
  </section>
</template>
