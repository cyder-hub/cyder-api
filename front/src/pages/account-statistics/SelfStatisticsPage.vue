<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { ChevronsUpDown, Search } from "lucide-vue-next";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger, DropdownMenuRadioGroup, DropdownMenuRadioItem } from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import SelfRecordModelFilter from "@/pages/account-record/SelfRecordModelFilter.vue";
import { RECORD_OPERATIONS, recordOptionLabel } from "@/pages/account-record/recordState";
import SelfStatisticsRangePicker from "./SelfStatisticsRangePicker.vue";
import SelfStatisticsModels from "./SelfStatisticsModels.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfCurrent, getSelfPrevious, getSelfModelsStatistics, getSelfStatisticsContext, resolveSelfStatistics } from "@/services/selfStatistics";
import { listSelfRecordOptions } from "@/services/selfRecords";
import { beginPageMeasurement } from "@/services/performance";
import type { SelfRecordOption } from "@/services/types/selfRecords";
import type { SelfStatisticsFilters, SelfStatisticsOperation, SelfStatisticsTimeSelection, SelfStatisticsTrendPoint } from "@/services/types/selfStatistics";
import { formatIntegerString, formatRequestCount, formatSeconds, formatTokenCount } from "@/utils/exactAmounts";
import { outputRateText } from "@/utils/operationsStatisticsPresentation";
import { personalCacheRatio, personalSuccessRate, personalTokenValue, personalWalletText } from "../personalStatisticsPresentation";
import { createSelfAnalysisState } from "./statisticsState";
import { ANALYSIS_TREND_COLORS, analysisComparison, analysisRequestKey, analysisTrendQuantity, analysisTrendSeries, analysisUtcOffset, type AnalysisTrendMetric } from "./analysisPresentation";
import { statisticsTimestamp, statisticsTrendTooltip } from "./statisticsPresentation";

const { t, locale } = useAppI18n(), route = useRoute(), router = useRouter();
const revision = ref(0), verification = ref(accountVerificationState());
const modelOpen = ref(false), modelSearch = ref(""), keyOpen = ref(false), searchDraft = ref("");
const selectedModel = ref<SelfRecordOption | null>(null), selectedNames = ref<Record<string, string>>({});
const readBlocked = () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible";
const urlSignature = (query: Record<string, unknown>) => JSON.stringify(Object.entries(query).sort(([a], [b]) => a.localeCompare(b)));
const controller = createSelfAnalysisState({ resolve: resolveSelfStatistics, current: getSelfCurrent, previous: getSelfPrevious, models: getSelfModelsStatistics, keys: getSelfStatisticsContext, modelOptions: listSelfRecordOptions,
  generation: currentAccountGeneration, blocked: readBlocked, beginMeasurement: () => beginPageMeasurement("SELF_STATISTICS"),
  writeUrl(query, mode) { if (urlSignature(route.query) !== urlSignature(query)) void router[mode]({ query }); },
}, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state, models: { ...controller.state.models } }; });
const query = computed(() => { revision.value; return { ...controller.query() }; });
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const data = computed(() => visible.value ? state.value.current.data : null);
const resolved = computed(() => visible.value ? state.value.resolution.data : null);
const previous = computed(() => visible.value ? state.value.previous.data : null);
const hasFilters = computed(() => Boolean(query.value.filters.model || query.value.filters.api_key_id || query.value.filters.operation));
const modelOptions = computed(() => {
  const items = state.value.modelOptions.data?.items ?? [];
  return selectedModel.value && !items.some(item => item.kind === selectedModel.value!.kind && item.id === selectedModel.value!.id) ? [...items, selectedModel.value] : items;
});
const modelLabel = computed(() => {
  const model = query.value.filters.model, option = modelOptions.value.find(option => option.kind === model?.kind && option.id === model.id);
  return model ? option ? recordOptionLabel(option) : t("selfStatistics.selectedModel") : t("selfStatistics.all");
});
const keyLabel = computed(() => {
  const id = query.value.filters.api_key_id, option = state.value.keys.data?.items.find(option => "id" in option && option.id === id);
  return id ? selectedNames.value[id] ?? option?.name ?? t("selfStatistics.selectedKey") : t("selfStatistics.all");
});
const pickerOptions = computed(() => {
  const items = state.value.keys.data?.items.filter(option => option.kind === "API_KEY") ?? [];
  const selected = query.value.filters.api_key_id;
  return selected && !items.some(option => "id" in option && option.id === selected) ? [{ kind: "API_KEY" as const, id: selected, name: keyLabel.value }, ...items] : items;
});
function filters(next: SelfStatisticsFilters) { controller.business(query.value.time, next); }
function chooseTime(time: SelfStatisticsTimeSelection) { controller.business(time, query.value.filters); }
function openModel(open: boolean) {
  modelOpen.value = open;
  if (!open) controller.closeOptions("models");
  else if (state.value.modelOptions.status === "idle" || state.value.modelOptions.status === "interrupted") controller.options("models", modelSearch.value);
}
function loadModels(reset = true) { controller.options("models", modelSearch.value, !reset); }
function chooseModel(option: SelfRecordOption | null) {
  selectedModel.value = option; openModel(false);
  filters({ ...query.value.filters, model: option ? { kind: option.kind, id: option.id } : undefined });
}
function openKey(open: boolean) {
  keyOpen.value = open;
  if (!open) controller.closeOptions("keys");
  else if (state.value.keys.status === "idle" || state.value.keys.status === "interrupted") controller.options("keys", searchDraft.value);
}
function chooseKey(value: string) {
  const option = state.value.keys.data?.items.find(option => "id" in option && option.id === value);
  if (option) selectedNames.value[value] = option.name;
  openKey(false); filters({ ...query.value.filters, api_key_id: value === "ALL" ? undefined : value });
}
function focusKeySearch(event: Event) { event.preventDefault(); void nextTick(() => document.getElementById("self-statistics-API_KEY-search")?.focus()); }
function focusFirstOption() { document.querySelector<HTMLElement>("[data-self-statistics-options] [role=menuitemradio]")?.focus(); }
function resetFilters() { selectedModel.value = null; selectedNames.value = {}; filters({}); }
function stop() { controller.pause(); openModel(false); openKey(false); }
function clearScope() { stop(); controller.clear(); selectedModel.value = null; selectedNames.value = {}; modelSearch.value = ""; searchDraft.value = ""; }
function visibilityChanged() { if (document.visibilityState !== "visible") stop(); else controller.resume(); }
const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange(value => { verification.value = value; if (value.pending || value.failed) stop(); else controller.resume(); });
watch(() => route.query, value => controller.restoreUrl(value));
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged); controller.restoreUrl(route.query, true); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); stop(); });
const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? "/";
const timestamp = (value: number) => statisticsTimestamp(value, resolved.value?.timezone ?? data.value?.timezone ?? "UTC");
const count = (value: string) => data.value?.query_complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfStatistics.unknown");
const changes = computed(() => data.value && previous.value ? analysisComparison(data.value.summary, previous.value.summary, data.value.query_complete, previous.value.query_complete) : null);
const comparisonHelp = computed(() => {
  const time = resolved.value;
  if (!time) return t("selfStatistics.comparisonHelp");
  return [t("selfStatistics.comparisonHelp"), time.timezone,
    `${t("selfStatistics.currentRange")}: ${timestamp(time.current.start_ms)} – ${timestamp(Math.max(time.current.start_ms, time.current.end_ms - 1))}`,
    time.previous ? `${t("selfStatistics.previousRange")}: ${timestamp(time.previous.start_ms)} – ${timestamp(time.previous.end_ms - 1)}` : t("selfStatistics.notComparable"),
    ...(time.adjustments.ambiguous_offset_resolved || time.adjustments.nonexistent_time_shifted || time.adjustments.end_clamped_to_period ? [t("selfStatistics.calendarAdjusted")] : []),
  ].join("\n");
});
const summary = computed(() => {
  const current = data.value, value = current?.summary;
  const token = value ? personalTokenValue(value.total_tokens, value.request_count, current!.query_complete) : null;
  const rate = value ? personalSuccessRate(value.success_count, value.request_count, current!.query_complete) : null;
  return [
    { key: "requests", label: t("selfStatistics.requests.total"), value: value ? count(value.request_count) : "/", change: changes.value?.requests },
    { key: "tokens", label: t("selfStatistics.metrics.TOKENS"), value: t("selfStatistics.unknown"), token, change: changes.value?.tokens },
    { key: "wallet", label: t("selfStatistics.wallet"), value: value ? personalWalletText(value.wallet, current!.query_complete, t("selfStatistics.unknown")) : "/", change: changes.value?.wallet },
    { key: "success", label: t("selfStatistics.successRate"), value: value ? rate ?? t(current!.query_complete ? "selfStatistics.noRequests" : "selfStatistics.unknown") : "/", change: changes.value?.success },
  ];
});
const tokenRows = computed(() => {
  const value = data.value;
  if (!value) return [];
  return (["input", "output", "uncached_input", "cache_read_input", "cache_write_input"] as const).map(key => {
    const quantity = value.tokens[key];
    const absentCacheWrite = key === "cache_write_input" && value.query_complete && BigInt(quantity.known_samples) === 0n && BigInt(quantity.unknown_samples) === 0n;
    return { key, label: t(`selfStatistics.tokens.${key}`), ...(absentCacheWrite ? { value: "0", partial: false } : personalTokenValue(quantity, value.summary.request_count, value.query_complete)) };
  });
});
const cacheRatio = computed(() => data.value ? personalCacheRatio(data.value.tokens.cache_ratio, data.value.query_complete) : null);
const performanceRows = computed(() => {
  const value = data.value;
  if (!value?.query_complete) return [];
  const p = value.performance;
  const rows: Array<{ key: string; label: string; text: string; hint: string }> = [];
  for (const key of ["ttft", "duration"] as const) {
    const ratio = p[key === "ttft" ? "average_ttft_ms" : "average_duration_ms"];
    const text = ratio ? formatSeconds(ratio.numerator, ratio.denominator) : null;
    if (text !== null) rows.push({ key, label: t(`selfStatistics.performance.${key}`), text: `${text} s`, hint: t(`selfStatistics.performance.${key}Help`, { count: integer(p[key === "ttft" ? "ttft_samples" : "duration_samples"]) }) });
  }
  for (const key of ["generation_output_rate", "end_to_end_output_rate"] as const) {
    const rate = p[key], text = outputRateText(rate, locale.value);
    if (text !== null) rows.push({ key, label: t(`statisticsLabels.rates.${key}`), text: `${text} tok/s`, hint: `${t(`statisticsLabels.rateDefinitions.${key}`)} · ${t("operationsStatistics.samples", { valid: integer(rate.valid_samples), missing: integer(rate.missing_samples), na: integer(rate.not_applicable_samples) })}` });
  }
  return rows;
});
const trendCharts: Array<{ kind: "REQUESTS" | "TOKENS" | "WALLET"; metrics: AnalysisTrendMetric[] }> = [
  { kind: "REQUESTS", metrics: ["REQUESTS", "SUCCESS", "ERROR", "CANCELLED"] },
  { kind: "TOKENS", metrics: ["INPUT_TOKENS", "OUTPUT_TOKENS"] },
  { kind: "WALLET", metrics: ["WALLET"] },
];
function trendValue(point: SelfStatisticsTrendPoint, metric: AnalysisTrendMetric): string {
  const complete = data.value?.query_complete ?? false;
  if (metric === "WALLET") return personalWalletText(point.wallet, complete, "0", false);
  const quantity = analysisTrendQuantity(point, metric);
  if (!quantity) return integer(complete ? point.requests[analysisRequestKey(metric)] : "0");
  const value = personalTokenValue(quantity, point.requests.total, complete);
  return integer(value.value ?? "0");
}
const trendTimestamp = (point: SelfStatisticsTrendPoint) => statisticsTimestamp(point.start_ms, data.value?.timezone ?? "UTC", data.value?.granularity === "DAY");
const charts = computed(() => {
  const value = data.value;
  const labels = value?.trend.map(point => { const time = trendTimestamp(point); return value.granularity === "DAY" ? time : time.slice(5, 16); }) ?? [];
  const varyingOffset = new Set(value?.trend.map(point => point.utc_offset_seconds)).size > 1;
  const walletAxisFormat = new Intl.NumberFormat(locale.value, { maximumSignificantDigits: 6 });
  return trendCharts.map(({ kind, metrics }) => {
    const option: EChartsOption = value ? {
      animationDuration: 180, color: metrics.map(metric => ANALYSIS_TREND_COLORS[metric]),
      legend: { top: 0, left: 0, icon: "roundRect", itemWidth: 14, itemHeight: 3, itemGap: 12, textStyle: { color: "#6b7280", fontSize: 11 } },
      tooltip: { trigger: "axis", renderMode: "html", confine: true, hideDelay: 0, transitionDuration: 0, backgroundColor: "#fff", borderColor: "#e5e7eb", padding: [10, 12], textStyle: { color: "#111827" },
        formatter: (params: unknown) => {
          const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
          const point = value.trend[items[0]?.dataIndex ?? -1];
          if (!point) return "";
          const note = varyingOffset && value.granularity !== "DAY" ? `${value.timezone} · ${analysisUtcOffset(point.utc_offset_seconds)}` : "";
          return statisticsTrendTooltip(trendTimestamp(point), metrics.map(metric => ({ label: t(`selfStatistics.metrics.${metric}`), value: trendValue(point, metric), color: ANALYSIS_TREND_COLORS[metric] })), note);
        },
      },
      grid: { left: 8, right: 12, top: 48, bottom: 24, containLabel: true },
      xAxis: { type: "category", boundaryGap: false, data: labels, axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
      yAxis: { type: "value", min: 0, minInterval: kind === "WALLET" ? 0 : 1, axisLabel: { color: "#6b7280", formatter: (amount: number) => kind === "TOKENS" ? formatTokenCount(BigInt(Math.round(amount)), locale.value) ?? "0" : kind === "REQUESTS" ? formatRequestCount(BigInt(Math.round(amount)), locale.value) ?? "0" : walletAxisFormat.format(amount) }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
      series: metrics.map(metric => {
        const values = analysisTrendSeries(value, metric), color = ANALYSIS_TREND_COLORS[metric];
        return { name: t(`selfStatistics.metrics.${metric}`), type: "line", showSymbol: values.length === 1, symbol: "circle", symbolSize: 5, connectNulls: false, data: values,
          itemStyle: { color }, lineStyle: { width: 2, color, type: "solid" },
        };
      }),
    } : {};
    return { kind, metrics, option };
  });
});
</script>

<template>
  <div class="app-page" data-self-usage-statistics><div class="app-page-shell">
    <div v-if="!visible" role="status" class="py-10 text-center text-sm text-gray-500">{{ t('common.loading') }}</div>
    <template v-else>
      <div class="grid min-w-0 grid-cols-2 gap-3 border-b border-gray-100 pb-4 lg:grid-cols-4 xl:grid-cols-[minmax(15rem,1.4fr)_repeat(3,minmax(0,1fr))_auto]" data-self-statistics-filters>
        <div class="col-span-2 min-w-0 xl:col-span-1"><p class="mb-1 text-xs text-gray-500">{{ t('selfStatistics.period') }}</p><SelfStatisticsRangePicker :time="query.time" :resolved="resolved" :resolve-today="controller.resolveToday" @apply="chooseTime" /></div>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t('selfStatistics.model') }}</p><SelfRecordModelFilter :open="modelOpen" v-model:search="modelSearch" :label="modelLabel" :options="modelOptions" :model-id="query.filters.model?.kind === 'PHYSICAL' ? query.filters.model.id : undefined" :logical-model-id="query.filters.model?.kind === 'LOGICAL' ? query.filters.model.id : undefined" :loading="state.modelOptions.status === 'loading'" :has-more="(state.modelOptions.data?.nextOffset ?? 0) < (state.modelOptions.data?.total ?? 0)" data-self-filter="MODEL" @update:open="openModel" @select="chooseModel" @search="loadModels()" @more="loadModels(false)"><SelfErrorNotice v-if="state.modelOptions.status === 'failure'" context="query" :reason="state.modelOptions.reason" :title="t('selfStatistics.optionsFailed')" retry-read @retry="controller.retry('modelOptions')" /></SelfRecordModelFilter></div>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t('selfStatistics.key') }}</p><DropdownMenu :open="keyOpen" :modal="false" @update:open="openKey"><DropdownMenuTrigger as-child><Button variant="outline" class="w-full min-w-0 justify-between gap-2 px-3 font-normal" :aria-label="`${t('selfStatistics.key')}: ${keyLabel}`" data-self-filter="API_KEY"><span class="truncate">{{ keyLabel }}</span><ChevronsUpDown class="size-4 shrink-0 text-gray-400" /></Button></DropdownMenuTrigger><DropdownMenuContent align="start" :collision-padding="12" class="w-80 max-w-[calc(100vw-2rem)]" data-self-statistics-options @open-auto-focus="focusKeySearch">
          <form class="flex gap-2 border-b border-gray-100 p-2" @submit.prevent="controller.options('keys', searchDraft)"><Input id="self-statistics-API_KEY-search" v-model="searchDraft" :aria-label="t('selfStatistics.search')" :placeholder="t('selfStatistics.search')" maxlength="100" @keydown.stop @keydown.down.prevent="focusFirstOption" @keydown.esc.prevent="openKey(false)" /><Button type="submit" variant="outline" size="icon" :disabled="state.keys.status === 'loading'" :aria-label="t('selfStatistics.search')"><Search /></Button></form>
          <SelfErrorNotice v-if="state.keys.status === 'failure'" context="query" :reason="state.keys.reason" :title="t('selfStatistics.optionsFailed')" retry-read @retry="controller.retry('keys')" />
          <DropdownMenuRadioGroup :model-value="query.filters.api_key_id ?? 'ALL'" @update:model-value="chooseKey(String($event))"><DropdownMenuRadioItem value="ALL">{{ t('selfStatistics.all') }}</DropdownMenuRadioItem><DropdownMenuRadioItem v-for="option in pickerOptions" :key="'id' in option ? option.id : option.name" :value="'id' in option ? option.id : ''" :data-self-option="'id' in option ? option.id : ''" class="whitespace-normal break-words">{{ option.name }}</DropdownMenuRadioItem></DropdownMenuRadioGroup>
          <Button v-if="(state.keys.data?.nextOffset ?? 0) < (state.keys.data?.total ?? 0)" variant="ghost" size="sm" class="w-full" :disabled="state.keys.status === 'loading'" @click="controller.options('keys', searchDraft, true)">{{ t('selfStatistics.more') }}</Button><p v-if="state.keys.status === 'loading'" role="status" class="px-2 py-2 text-xs text-gray-500">{{ t('common.loading') }}</p>
        </DropdownMenuContent></DropdownMenu></div>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t('selfStatistics.operation') }}</p><Select :model-value="query.filters.operation ?? 'ALL'" @update:model-value="filters({ ...query.filters, operation: $event === 'ALL' ? undefined : $event as SelfStatisticsOperation })"><SelectTrigger class="w-full" :aria-label="t('selfStatistics.operation')" data-self-filter="OPERATION"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t('selfStatistics.all') }}</SelectItem><SelectItem v-for="operation in RECORD_OPERATIONS" :key="operation" :value="operation">{{ t(`selfStatistics.operations.${operation}`) }}</SelectItem></SelectContent></Select></div>
        <div class="flex min-w-0 items-end justify-end gap-2 lg:col-span-3 xl:col-span-1" data-self-statistics-actions>
          <Button variant="ghost" size="sm" :disabled="!hasFilters" data-self-reset @click="resetFilters">{{ t('selfStatistics.reset') }}</Button><HelpHint :label="t('selfStatistics.help')"><p>{{ t('selfStatistics.evidenceHelp') }}</p><p v-if="resolved">{{ resolved.timezone }} · {{ t('selfStatistics.asOf', { time: timestamp(resolved.as_of_ms) }) }}</p><p v-if="data && !data.query_complete">{{ t('selfStatistics.building') }}</p></HelpHint>
        </div>
      </div>
      <SelfErrorNotice v-if="state.resolution.status === 'failure'" context="query" :reason="state.resolution.reason" :title="t('selfStatistics.timeFailed')" retry-read @retry="controller.retry('resolution')" />
      <section class="min-w-0 border-b border-gray-100 pb-5" data-self-statistics-summary>
        <div class="flex items-center gap-1"><h2 class="text-base font-semibold">{{ t('selfStatistics.summary') }}</h2><HelpHint :label="t('selfStatistics.comparison')" :content="comparisonHelp" /></div>
        <SelfErrorNotice v-if="state.current.status === 'failure'" context="query" :reason="state.current.reason" :title="t('selfStatistics.loadFailed')" retry-read @retry="controller.retry('current')" />
        <SelfErrorNotice v-if="state.previous.status === 'failure'" context="query" :reason="state.previous.reason" :title="t('selfStatistics.previousFailed')" retry-read @retry="controller.retry('previous')" />
        <dl class="mt-4 grid min-w-0 grid-cols-2 gap-x-5 gap-y-4 sm:grid-cols-4" data-self-statistics-totals><div v-for="item in summary" :key="item.key" class="min-w-0" :data-self-summary="item.key"><dt class="text-xs text-gray-500">{{ item.label }}</dt><dd class="mt-1 break-words text-lg font-semibold tabular-nums"><Skeleton v-if="!data && !['failure'].includes(state.current.status) && state.resolution.status !== 'failure'" class="h-6 w-20" /><template v-else-if="data && item.token?.value !== null && item.token"><TokenAmount :value="item.token.value" /></template><span v-else>{{ data || !item.token ? item.value : '/' }}</span></dd>
          <dd v-if="data" class="mt-1 text-xs text-gray-500" :data-self-comparison="item.key"><Skeleton v-if="state.previous.status === 'loading' || state.previous.status === 'idle'" class="h-3 w-16" /><span v-else>{{ item.change ?? t('selfStatistics.notComparable') }}</span></dd>
        </div></dl>
      </section>
      <div v-if="data" class="grid min-w-0 gap-6 border-b border-gray-100 pb-5 lg:grid-cols-2 xl:grid-cols-3" data-self-statistics-details>
        <section class="min-w-0"><h3 class="text-sm font-semibold">{{ t('selfStatistics.requestDetails') }}</h3><dl class="mt-2 space-y-2"><div v-for="key in (['success', 'error', 'cancelled'] as const)" :key="key" class="flex items-center justify-between gap-3 text-sm"><dt class="text-xs text-gray-500">{{ t(`selfStatistics.requests.${key}`) }}</dt><dd class="tabular-nums">{{ count(data.requests[key]) }}</dd></div></dl></section>
        <section class="min-w-0"><h3 class="text-sm font-semibold">{{ t('selfStatistics.tokenDetails') }}</h3><dl class="mt-2 space-y-2"><div v-for="row in tokenRows" :key="row.key" class="flex items-center justify-between gap-3 text-sm"><dt class="text-xs text-gray-500">{{ row.label }}</dt><dd class="tabular-nums"><template v-if="row.value !== null"><TokenAmount :value="row.value" /></template><span v-else>{{ t('selfStatistics.unknown') }}</span></dd></div><div v-if="cacheRatio !== null" class="flex items-center justify-between gap-3 text-sm"><dt class="flex items-center gap-1 text-xs text-gray-500">{{ t('selfStatistics.cacheRatio') }}<HelpHint :label="t('selfStatistics.cacheRatio')" :content="`${t('selfHome.cacheRatioHelp')} ${t('statisticsLabels.cacheSamples', { count: integer(data.tokens.cache_ratio.valid_samples) })}`" class="size-4" /></dt><dd class="tabular-nums">{{ cacheRatio }}</dd></div></dl></section>
        <section class="min-w-0"><h3 class="text-sm font-semibold">{{ t('selfStatistics.performance.title') }}</h3><dl class="mt-2 space-y-2"><div v-for="row in performanceRows" :key="row.key" class="flex items-center justify-between gap-3 text-sm" :data-self-performance="row.key"><dt class="flex min-w-0 items-center gap-1 text-xs text-gray-500">{{ row.label }}<HelpHint :label="row.label" :content="row.hint" class="size-4" /></dt><dd class="shrink-0 whitespace-nowrap tabular-nums">{{ row.text }}</dd></div></dl><p v-if="performanceRows.length === 0" class="mt-2 text-xs text-gray-500">{{ t('selfStatistics.noPerformanceSamples') }}</p></section>
      </div>
      <section class="min-w-0 border-b border-gray-100 pb-5" data-self-statistics-trend>
        <h2 class="text-base font-semibold">{{ t('selfStatistics.trend') }}</h2>
        <div class="mt-4 grid min-w-0 gap-6 xl:grid-cols-2"><article v-for="trend in charts" :key="trend.kind" class="relative min-w-0" :class="trend.kind === 'REQUESTS' && 'xl:col-span-2'">
          <h3 class="text-sm font-medium">{{ t(`selfStatistics.trends.${trend.kind}`) }}<span v-if="trend.kind === 'WALLET' && data" class="ml-2 text-xs font-normal text-gray-500">{{ data.summary.wallet.currency }}</span></h3>
          <div class="mt-3 h-64 w-full min-w-0" :data-self-statistics-chart="trend.kind"><ECharts v-if="data" class="h-full w-full" :option="trend.option" /><Skeleton v-else-if="state.current.status !== 'failure' && state.resolution.status !== 'failure'" class="size-full" /></div>
          <div v-if="data" class="sr-only left-0 top-0" :data-self-statistics-trend-data="trend.kind"><Table><caption>{{ t(`selfStatistics.trends.${trend.kind}`) }}</caption><TableHeader><TableRow><TableHead>{{ t('selfStatistics.bucket') }}</TableHead><TableHead v-for="metric in trend.metrics" :key="metric">{{ t(`selfStatistics.metrics.${metric}`) }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="point in data.trend" :key="point.start_ms"><TableCell>{{ trendTimestamp(point) }}<template v-if="data.granularity !== 'DAY'"> · {{ analysisUtcOffset(point.utc_offset_seconds) }}</template></TableCell><TableCell v-for="metric in trend.metrics" :key="metric">{{ trendValue(point, metric) }}</TableCell></TableRow></TableBody></Table></div>
        </article></div>
      </section>
      <SelfStatisticsModels :block="state.models" :grouping="query.grouping" :order="query.order" :page="query.page" :currency="data?.summary.wallet.currency" @change="controller.table" @retry="controller.retry('models')" />
    </template>
  </div></div>
</template>
