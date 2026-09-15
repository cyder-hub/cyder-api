<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import * as dashboardService from "@/services/dashboard";
import * as costAnalysisService from "@/services/costAnalysis";
import { getApiKeyList } from "@/services/apiKeys";
import { getProviderSummaryList } from "@/services/providers";
import type {
  ApiKeyItem,
  CostAnalysisPeriodMoney,
  CostAnalysisPeriodSummaryResponse,
  CostAnalysisPeriodTopRow,
  ProviderSummaryItem,
  UsageStatsPeriod,
} from "@/services/types";
import { buildEmptyUsageAggregate } from "@/services/types";
import {
  createConsumptionLoadGate,
  consumptionPeriodScope,
  useConsumptionPeriod,
} from "@/composables/useConsumptionPeriod";

type Bucket = {
  time: number;
  label: string;
  success: number;
  error: number;
  requestCount: number;
  input: number;
  cacheWrite: number;
  cacheRead: number;
  output: number;
  tokenCount: number | null;
  originalCosts: CostAnalysisPeriodMoney[];
};

const { t, locale } = useI18n();
const { period, range } = useConsumptionPeriod();
const apiKeyId = ref("ALL");
const providerId = ref("ALL");
const apiKeys = ref<ApiKeyItem[]>([]);
const providers = ref<ProviderSummaryItem[]>([]);
const usagePeriods = ref<UsageStatsPeriod[]>([]);
const periodSummary = ref<CostAnalysisPeriodSummaryResponse | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);
function emptyBucket(time: number, interval: "hour" | "day"): Bucket {
  const date = new Date(time);
  return {
    time,
    label: new Intl.DateTimeFormat(
      locale.value,
      interval === "hour"
        ? { hour: "2-digit", minute: "2-digit" }
        : { month: "2-digit", day: "2-digit" },
    ).format(date),
    success: 0,
    error: 0,
    requestCount: 0,
    input: 0,
    cacheWrite: 0,
    cacheRead: 0,
    output: 0,
    tokenCount: null,
    originalCosts: [],
  };
}

function bucketStart(time: number, interval: "hour" | "day"): number {
  const date = new Date(time);
  if (interval === "hour") date.setMinutes(0, 0, 0); else date.setHours(0, 0, 0, 0);
  return date.getTime();
}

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
      row.requestCount += item.request_count;
      row.input += item.usage.token_uncached_input.known_sum;
      row.cacheWrite += item.usage.token_cache_write.known_sum;
      row.cacheRead += item.usage.token_cache_read.known_sum;
      row.output += item.usage.token_output.known_sum;
    }
    values.set(key, row);
  }
  for (const point of periodSummary.value?.trend ?? []) {
    const key = bucketStart(point.bucket.bucket_start_ms, range.value.interval);
    const row = values.get(key) ?? emptyBucket(key, range.value.interval);
    row.requestCount = point.request_count;
    row.tokenCount = point.token_count;
    row.originalCosts = point.original_costs;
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
const requestCount = computed(() =>
  periodSummary.value?.totals.request_count ??
  buckets.value.reduce((sum, item) => sum + item.success + item.error, 0),
);
function formatPicoAmount(value: string | null | undefined): string {
  if (value == null || !/^\d+$/.test(value)) return t("common.notAvailable");
  const digits = value.padStart(13, "0");
  const integer = digits.slice(0, -12);
  const fraction = digits.slice(-12).replace(/0+$/, "");
  return fraction ? `${integer}.${fraction}` : integer;
}
function picoNumber(value: string | null | undefined): number | null {
  if (value == null || !/^\d+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isFinite(parsed) ? parsed / 1_000_000_000_000 : null;
}
const spendRows = computed(() => {
  const summary = periodSummary.value;
  return summary?.totals.original_costs ?? [];
});
const costCurrencies = computed(() => {
  const currencies = new Set<string>();
  for (const item of spendRows.value) currencies.add(item.currency_code);
  for (const bucket of buckets.value) {
    for (const item of bucket.originalCosts) currencies.add(item.currency_code);
  }
  return [...currencies].sort();
});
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
interface TooltipItem {
  axisValueLabel?: unknown;
  marker?: unknown;
  seriesName?: unknown;
  value?: unknown;
  dataIndex?: number;
}
const tooltipFormatter = (
  params: unknown,
  formatValue: (value: number, dataIndex?: number, item?: TooltipItem) => string,
): string => {
  const items = (Array.isArray(params) ? params : [params])
    .filter((item): item is TooltipItem => Boolean(item) && typeof item === "object")
    .map((item) => ({ ...item, numericValue: typeof item.value === "number" ? item.value : Number(item.value) }))
    .filter((item) => Number.isFinite(item.numericValue) && item.numericValue > 0);
  if (!items.length) return "";
  const title = typeof items[0]?.axisValueLabel === "string" ? items[0].axisValueLabel : "";
  const content = [
    title ? `<div style="margin-bottom:6px;font-weight:600">${title}</div>` : "",
    ...items.map((item) => `${typeof item.marker === "string" ? item.marker : ""}${String(item.seriesName ?? "")}<span style="float:right;margin-left:20px;font-weight:600">${formatValue(item.numericValue, item.dataIndex, item)}</span>`),
  ].filter(Boolean).join("<br/>");
  return `<div style="min-width:120px;border-radius:6px;background:rgba(17,24,39,.94);padding:9px 11px;color:#f9fafb;box-shadow:0 8px 24px rgba(15,23,42,.16)">${content}</div>`;
};
const baseOption = (
  series: EChartsOption["series"],
  formatValue: (
    value: number,
    _dataIndex?: number,
    _item?: TooltipItem,
  ) => string = (value) => integerFormatter.value.format(value),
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
  legend: { type: "scroll", top: 0, right: 8, icon: "roundRect", itemWidth: 8, itemHeight: 8, textStyle: { color: "#6b7280", fontSize: 11 } },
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
  { name: t("dashboard.period.cacheWrite"), type: "bar", stack: "tokens", barMaxWidth: 28, data: buckets.value.map((item) => item.cacheWrite) },
  { name: t("dashboard.period.cacheRead"), type: "bar", stack: "tokens", barMaxWidth: 28, data: buckets.value.map((item) => item.cacheRead) },
  { name: t("dashboard.period.output"), type: "bar", stack: "tokens", barMaxWidth: 28, itemStyle: { borderRadius: [3, 3, 0, 0] }, data: buckets.value.map((item) => item.output) },
]));
const costOption = computed(() => baseOption(
  costCurrencies.value.map((currency) => ({
    name: currency,
    type: "bar",
    barMaxWidth: 22,
    itemStyle: { borderRadius: [3, 3, 0, 0] },
    data: buckets.value.map((bucket) =>
      picoNumber(
        bucket.originalCosts.find((item) => item.currency_code === currency)
          ?.amount_picos,
      ),
    ),
  })),
  (_value, dataIndex, item) => {
    const currency = typeof item?.seriesName === "string" ? item.seriesName : "";
    const amount = buckets.value[dataIndex ?? -1]?.originalCosts.find(
      (candidate) => candidate.currency_code === currency,
    );
    return formatPicoAmount(amount?.amount_picos);
  },
));

const topSections = computed(() => [
  { key: "cost" as const, title: t("dashboard.period.top.cost"), rows: periodSummary.value?.top.cost ?? [] },
  { key: "requests" as const, title: t("dashboard.period.top.requests"), rows: periodSummary.value?.top.requests ?? [] },
  { key: "tokens" as const, title: t("dashboard.period.top.tokens"), rows: periodSummary.value?.top.tokens ?? [] },
]);
function topName(row: CostAnalysisPeriodTopRow): string {
  return `${row.provider_name} / ${row.model_name}`;
}
function topValue(kind: (typeof topSections.value)[number]["key"], row: CostAnalysisPeriodTopRow): string {
  if (kind === "cost" && row.value.metric === "COST") {
    return row.value.original_costs
      .map((item) => `${item.currency_code} ${formatPicoAmount(item.amount_picos)}`)
      .join(" · ");
  }
  if (kind === "requests" && row.value.metric === "REQUESTS") {
    return integerFormatter.value.format(row.value.request_count);
  }
  if (kind === "tokens" && row.value.metric === "TOKENS") {
    return integerFormatter.value.format(row.value.token_count);
  }
  return t("common.notAvailable");
}

const loadGate = createConsumptionLoadGate();
let projectionRetryTimer: ReturnType<typeof setTimeout> | null = null;

function clearProjectionRetry(): void {
  if (projectionRetryTimer !== null) {
    clearTimeout(projectionRetryTimer);
    projectionRetryTimer = null;
  }
}

function scheduleProjectionRetry(): void {
  if (projectionRetryTimer !== null) return;
  projectionRetryTimer = setTimeout(() => {
    projectionRetryTimer = null;
    void load();
  }, 3_000);
}

async function load(): Promise<void> {
  clearProjectionRetry();
  const generation = loadGate.begin();
  loading.value = true;
  error.value = null;
  const selectedApiKey = apiKeyId.value === "ALL" ? undefined : Number(apiKeyId.value);
  const selectedProvider = providerId.value === "ALL" ? undefined : Number(providerId.value);
  const params = new URLSearchParams({ interval: range.value.interval, start_time: String(range.value.start.getTime()), end_time: String(range.value.end.getTime()), group_by: "provider", metric: "request_count", top_n: "10", include_others: "true" });
  if (selectedApiKey) params.set("api_key_id", String(selectedApiKey));
  if (selectedProvider) params.set("provider_id", String(selectedProvider));
  const scope = consumptionPeriodScope(range.value, Intl.DateTimeFormat().resolvedOptions().timeZone, {
    ...(selectedApiKey ? { api_key_id: selectedApiKey } : {}),
    ...(selectedProvider ? { provider_id: selectedProvider } : {}),
  });
  const results = await Promise.allSettled([
    dashboardService.getUsageStats(params),
    costAnalysisService.getCostAnalysisPeriodSummary({
      scope,
      interval: range.value.interval.toUpperCase() as "HOUR" | "DAY",
    }),
  ]);
  if (!loadGate.isCurrent(generation)) return;
  let projectionRebuilding = false;
  if (results[1].status === "rejected") {
    const status = await costAnalysisService
      .getCostAnalysisStatus()
      .catch(() => null);
    if (!loadGate.isCurrent(generation)) return;
    projectionRebuilding = status?.mode === "REBUILDING";
    if (projectionRebuilding) scheduleProjectionRetry();
  }
  usagePeriods.value = results[0].status === "fulfilled" ? results[0].value : [];
  periodSummary.value = results[1].status === "fulfilled" ? results[1].value : null;
  if (
    !projectionRebuilding &&
    results[1].status === "rejected"
  ) {
    error.value = t("dashboard.period.loadFailed");
  }
  loading.value = false;
}
watch([period, apiKeyId, providerId], () => void load());
onMounted(async () => {
  const [keyResult, providerResult] = await Promise.allSettled([
    getApiKeyList(),
    getProviderSummaryList(),
  ]);
  apiKeys.value = keyResult.status === "fulfilled" ? keyResult.value : [];
  providers.value = providerResult.status === "fulfilled" ? providerResult.value : [];
  await load();
});
onBeforeUnmount(clearProjectionRetry);
</script>

<template>
  <section id="cost" class="space-y-4">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div class="flex flex-wrap gap-2">
        <label class="sr-only" for="dashboard-period-range">{{ t("dashboard.period.range") }}</label>
        <Select v-model="period"><SelectTrigger id="dashboard-period-range" class="w-40"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="value in ['today','yesterday','last7','last30','month','previousMonth']" :key="value" :value="value">{{ t(`dashboard.period.ranges.${value}`) }}</SelectItem></SelectContent></Select>
        <label class="sr-only" for="dashboard-period-provider">{{ t("dashboard.period.provider") }}</label>
        <Select v-model="providerId"><SelectTrigger id="dashboard-period-provider" class="w-56"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("dashboard.period.allProviders") }}</SelectItem><SelectItem v-for="provider in providers" :key="provider.id" :value="String(provider.id)">{{ provider.name }}</SelectItem></SelectContent></Select>
        <label class="sr-only" for="dashboard-period-api-key">{{ t("dashboard.period.apiKey") }}</label>
        <Select v-model="apiKeyId"><SelectTrigger id="dashboard-period-api-key" class="w-56"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("dashboard.period.allApiKeys") }}</SelectItem><SelectItem v-for="key in apiKeys" :key="key.id" :value="String(key.id)">{{ key.name }}</SelectItem></SelectContent></Select>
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
        <div data-dashboard-period-spend class="mt-1 flex flex-wrap gap-x-4 gap-y-1 font-mono text-sm font-semibold">
          <span v-for="item in spendRows" :key="item.currency_code" :data-currency="item.currency_code">
            {{ item.currency_code }} {{ formatPicoAmount(item.amount_picos) }}
          </span>
          <span v-if="!spendRows.length">{{ t("common.notAvailable") }}</span>
        </div>
      </div>
      <div>
        <p class="text-xs text-muted-foreground">{{ t("dashboard.period.cacheRate") }}</p>
        <p class="mt-1 text-xl font-semibold tabular-nums">{{ cacheRate == null ? t("common.notAvailable") : `${(cacheRate * 100).toFixed(1)}%` }}</p>
      </div>
    </div>
    <div class="grid items-start gap-x-6 gap-y-5 xl:grid-cols-3" :class="loading && 'opacity-60'">
      <section data-dashboard-period-cost-chart class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.cost") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :data-cost-currencies="costCurrencies.join(',')" :style="{ height: '100%', width: '100%' }" :option="costOption" /></div></section>
      <section class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.requests") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :style="{ height: '100%', width: '100%' }" :option="requestOption" /></div></section>
      <section class="min-h-0 overflow-hidden bg-muted/20 px-2 pt-3"><h2 class="px-2 text-sm font-semibold">{{ t("dashboard.period.tokens") }}</h2><div class="h-72 min-h-72 max-h-72 overflow-hidden"><ECharts class="h-full w-full" :style="{ height: '100%', width: '100%' }" :option="tokenOption" /></div></section>
    </div>
    <div class="grid gap-4 lg:grid-cols-3">
      <section v-for="section in topSections" :key="section.key" :data-dashboard-period-top="section.key" class="min-w-0 border border-border bg-muted/20 p-3">
        <h2 class="text-sm font-semibold">{{ section.title }}</h2>
        <p v-if="section.key === 'cost'" class="mt-1 text-[11px] text-muted-foreground">
          {{ t("dashboard.period.top.costRanking") }}
        </p>
        <ol v-if="section.rows.length" class="mt-3 space-y-2">
          <li v-for="(row, index) in section.rows" :key="`${section.key}-${row.provider_id}-${row.model_id}-${index}`" class="flex min-w-0 items-start justify-between gap-3 border-t border-border/60 pt-2 text-xs">
            <span class="min-w-0 break-words text-muted-foreground"><span class="mr-1 font-mono text-[10px] text-foreground">{{ index + 1 }}.</span>{{ topName(row) }}</span>
            <span class="max-w-[58%] break-words text-right font-mono font-medium text-foreground">{{ topValue(section.key, row) }}</span>
          </li>
        </ol>
        <p v-else class="mt-3 text-xs text-muted-foreground">{{ t("dashboard.period.top.empty") }}</p>
      </section>
    </div>
    <section v-if="usageEvidenceRows.length" data-dashboard-usage-evidence class="space-y-3 border-t border-border pt-4">
      <div class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
        <h2 class="text-sm font-semibold">{{ t("dashboard.period.evidence") }}</h2>
        <p class="text-xs text-muted-foreground">{{ t("dashboard.period.dataBasis") }}</p>
      </div>
      <div class="min-w-0">
        <Table>
          <TableHeader>
            <TableRow class="hover:bg-transparent">
              <TableHead>{{ t("dashboard.period.meter") }}</TableHead>
              <TableHead class="text-right">{{ t("dashboard.period.knownUsage") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="item in usageEvidenceRows" :key="item.key">
              <TableCell class="font-medium">{{ t(`dashboard.period.${item.key}`) }}</TableCell>
              <TableCell class="text-right font-mono tabular-nums">{{ integerFormatter.format(item.aggregate.known_sum) }}</TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>
      <p v-if="usageEvidence.usage_partial_count || usageEvidence.token_usage_gap_count" class="text-xs text-muted-foreground">{{ t("dashboard.period.observedCacheRate") }}</p>
    </section>
  </section>
</template>
