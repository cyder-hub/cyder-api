<script setup lang="ts">
import TokenAmount from "@/components/TokenAmount.vue";
import { zeroFilledSeries } from "@/utils/statisticsPresentation";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from "vue";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import type { StatsStripItem } from "@/components/StatsStrip.vue";
import { ChevronsUpDown, Search } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import SelfRecordModelFilter from "@/pages/account-record/SelfRecordModelFilter.vue";
import { RECORD_OPERATIONS, recordOptionLabel } from "@/pages/account-record/recordState";
import { listSelfRecordOptions } from "@/services/selfRecords";
import type { SelfRecordOption } from "@/services/types/selfRecords";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger, DropdownMenuRadioGroup, DropdownMenuRadioItem } from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import HelpHint from "@/components/HelpHint.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfStatisticsContext, getSelfUsageStatistics } from "@/services/selfStatistics";
import { beginPageMeasurement } from "@/services/performance";
import { createInitialRead } from "@/services/initialRead";
import { SELF_STATISTICS_PRESETS, type SelfStatisticsGroup, type SelfStatisticsGrouping, type SelfStatisticsOption, type SelfStatisticsTotals } from "@/services/types/selfStatistics";
import { outputRateText } from "@/utils/operationsStatisticsPresentation";
import { formatIntegerString, formatRequestCount, formatTokenCount } from "@/utils/exactAmounts";
import { createSelfStatisticsState } from "./statisticsState";
import { statisticsTimestamp, statisticsTrendTooltip, statisticsCacheRatio, statisticsGroupKey, statisticsTokenMetric, statisticsTokenText, statisticsTokenTotal, statisticsTrendSeries, statisticsWalletText, type SelfStatisticsMetric } from "./statisticsPresentation";

const { t, locale } = useAppI18n();
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createSelfStatisticsState({ usage: getSelfUsageStatistics, context: getSelfStatisticsContext,
  beginMeasurement: () => beginPageMeasurement("SELF_STATISTICS"),
  generation: currentAccountGeneration, blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible" }, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const data = computed(() => visible.value ? state.value.value : null);
const groups = computed(() => data.value ? (state.value.grouping === "PHYSICAL" ? data.value.physical : data.value.logical) : null);
const trendGroups: Array<{ key: "REQUESTS" | "TOKENS" | "WALLET"; metrics: SelfStatisticsMetric[] }> = [
  { key: "REQUESTS", metrics: ["REQUESTS", "SUCCESS", "FAILED"] },
  { key: "TOKENS", metrics: ["INPUT_TOKENS", "OUTPUT_TOKENS", "TOKENS"] },
  { key: "WALLET", metrics: ["WALLET"] },
];
const trendMetrics = trendGroups.flatMap(group => group.metrics);
const hasFilters = computed(() => Boolean(state.value.filters.model || state.value.filters.api_key_id || state.value.filters.operation));
const groupingKinds: SelfStatisticsGrouping[] = ["PHYSICAL", "LOGICAL"];
type Picker = "API_KEY";
const pickerOpen = ref<Picker | null>(null);
const searchDraft = ref("");
const selectedNames = ref<Record<string, string>>({});
const modelOpen = ref(false);
const modelSearch = ref("");
const currentModels = ref<SelfRecordOption[]>([]);
const historicalModels = ref<SelfRecordOption[]>([]);
const selectedModel = ref<SelfRecordOption | null>(null);
const modelTotal = ref(0);
const modelsLoading = ref(false);
const modelsFailed = ref(false);
const modelReason = ref<SelfQueryReason>("UNAVAILABLE");
let modelRequest: AbortController | null = null;
const modelOptions = computed(() => {
  const items = new Map<string, SelfRecordOption>();
  for (const option of [...currentModels.value, ...historicalModels.value, ...(selectedModel.value ? [selectedModel.value] : [])]) {
    const key = `${option.kind}:${option.id}`;
    if (!items.has(key)) items.set(key, option);
  }
  return [...items.values()];
});
async function loadModels(reset = true): Promise<void> {
  if (!visible.value || document.visibilityState !== "visible") return;
  modelRequest?.abort();
  const request = new AbortController(), generation = currentAccountGeneration();
  modelRequest = request; modelsLoading.value = true; modelsFailed.value = false;
  try {
    const result = await listSelfRecordOptions(modelSearch.value.trim(), reset ? 0 : historicalModels.value.length, request.signal);
    if (request.signal.aborted || modelRequest !== request || generation !== currentAccountGeneration() || !visible.value) return;
    currentModels.value = result.current_items;
    historicalModels.value = reset ? result.items : [...historicalModels.value, ...result.items];
    modelTotal.value = result.total;
  } catch (error) {
    if (!request.signal.aborted && modelRequest === request && generation === currentAccountGeneration()) { modelsFailed.value = true; modelReason.value = selfQueryReason(error); }
  } finally { if (modelRequest === request) { modelRequest = null; modelsLoading.value = false; } }
}
function chooseModel(option: SelfRecordOption | null): void {
  selectedModel.value = option; modelOpen.value = false;
  void controller.filters({ ...state.value.filters, model: option ? { kind: option.kind, id: option.id } : undefined });
}

function timestamp(value: number): string { return statisticsTimestamp(value, data.value?.timezone ?? "UTC"); }
const integer = (value: number | string) => formatIntegerString(String(value), locale.value) ?? t("selfStatistics.unknown");
const rates = computed(() => data.value ? (['generation_output_rate', 'end_to_end_output_rate'] as const).map(key => ({key, rate:data.value!.totals[key], text:outputRateText(data.value!.totals[key],locale.value)})) : []);
const coverage = computed(() => data.value?.query_complete ?? false);
function count(value: number | string): string { return `${coverage.value ? "" : "≥"}${formatRequestCount(value, locale.value) ?? t('selfStatistics.unknown')}`; }
function token(value: SelfStatisticsTotals["tokens"]["input"], totals: SelfStatisticsTotals): string {
  return statisticsTokenText(value, totals.requests.total, coverage.value, t("selfStatistics.unknown"), locale.value);
}
function wallet(totals: SelfStatisticsTotals, aggregate = true): string { return statisticsWalletText(totals, coverage.value, t("selfStatistics.unknown"), aggregate); }
function trendValue(totals: SelfStatisticsTotals, metric: SelfStatisticsMetric): string {
  if (metric === "WALLET") return wallet(totals);
  const quantity = statisticsTokenMetric(totals, metric);
  if (quantity) return token(quantity, totals);
  return count(totals.requests[metric === "REQUESTS" ? "total" : metric === "SUCCESS" ? "success" : "failed"]);
}
function groupName(group: SelfStatisticsGroup): string {
  if (group.kind === "PHYSICAL_DIRECT") return t("selfStatistics.direct");
  return group.name ?? t("selfStatistics.unknownModel");
}
const summary = computed<StatsStripItem[]>(() => {
  const value = data.value?.totals;
  if (!value) return [];
  return [
    ...(["total", "success", "failed", "cancelled"] as const).map((key) => ({ key, label: t(`selfStatistics.requests.${key}`), value: count(value.requests[key]) })),
    ...(["input", "uncached_input", "cache_write_input", "cache_read_input", "output"] as const).map((key) => ({ key, label: t(`selfStatistics.tokens.${key}`), value: token(value.tokens[key], value), tokenValue: (BigInt(value.requests.total) > 0n || !coverage.value) && BigInt(value.tokens[key].known_samples) === 0n && BigInt(value.tokens[key].known_sum) === 0n ? null : value.tokens[key].known_sum, partial: !coverage.value || BigInt(value.tokens[key].unknown_samples) > 0n })),
    { key: "wallet", label: t("selfStatistics.wallet"), value: wallet(value) },
    ...(coverage.value && statisticsCacheRatio(value) !== null ? [{ key: "ratio", label: t("selfStatistics.cacheRatio"), value: statisticsCacheRatio(value)! }] : []),
    ...rates.value.map(rate => ({ key: rate.key, label: t(`statisticsV22.rates.${rate.key}`), value: rate.text === null ? t("selfStatistics.unknown") : `${rate.key === "end_to_end_output_rate" ? "≈" : ""}${rate.text} tok/s`, title: `${t(`statisticsV22.rateDefinitions.${rate.key}`)} · ${t("operationsStatistics.samples", {valid:integer(rate.rate.valid_samples),missing:integer(rate.rate.missing_samples),na:integer(rate.rate.not_applicable_samples)})}` })),
  ];
});
const modelLabel = computed(() => { const model = state.value.filters.model; const option = modelOptions.value.find(option => option.kind === model?.kind && option.id === model.id); return model ? option ? recordOptionLabel(option) : t("selfStatistics.selectedModel") : t("selfStatistics.all"); });
const keyLabel = computed(() => state.value.filters.api_key_id ? selectedNames.value[`API_KEY:${state.value.filters.api_key_id}`] ?? t("selfStatistics.selectedKey") : t("selfStatistics.all"));
const selectedOption = computed(() => {
  return state.value.filters.api_key_id ?? "ALL";
});
function optionValue(option: SelfStatisticsOption): string { return "id" in option ? option.id : option.operation; }
function optionLabel(option: SelfStatisticsOption): string { return option.kind === "OPERATION" ? t(`selfStatistics.operations.${option.operation}`) : option.name; }
const pickerOptions = computed(() => {
  const items = state.value.options.map((item) => ({ value: optionValue(item), label: optionLabel(item) }));
  if (selectedOption.value !== "ALL" && !items.some((item) => item.value === selectedOption.value)) {
    items.unshift({ value: selectedOption.value, label: keyLabel.value });
  }
  return items;
});
const pickers = computed(() => [
  { kind: "API_KEY" as const, label: t("selfStatistics.key"), value: keyLabel.value },
]);
function openPicker(kind: Picker, open: boolean): void {
  if (!open) { if (pickerOpen.value === kind) pickerOpen.value = null; return; }
  searchDraft.value = ""; pickerOpen.value = kind;
  void controller.optionKind(kind);
}
function focusPickerSearch(event: Event, kind: Picker): void {
  event.preventDefault(); void nextTick(() => document.getElementById(`self-statistics-${kind}-search`)?.focus());
}
function focusFirstOption(): void { document.querySelector<HTMLElement>("[data-self-statistics-options] [role=menuitemradio]")?.focus(); }
function searchOptions(): void { controller.state.optionSearch = searchDraft.value; void controller.options(); }
function chooseOption(value: string): void {
  const next = { ...state.value.filters };
  const option = state.value.options.find((item) => optionValue(item) === value);
  if (option && "id" in option) selectedNames.value[`${option.kind}:${option.id}`] = option.name;
  next.api_key_id = value === "ALL" ? undefined : value;
  pickerOpen.value = null; void controller.filters(next);
}
function resetFilters(): void { selectedNames.value = {}; selectedModel.value = null; modelSearch.value = ""; void controller.filters({}); void loadModels(); }
function stop(): void {controller.pause();modelRequest?.abort();modelRequest=null;modelsLoading.value=false;modelOpen.value=false;}
const initialRead=createInitialRead(()=>{void controller.load();void loadModels();},()=>!visible.value||document.visibilityState!=="visible");
function visibilityChanged(): void {if(document.visibilityState!=="visible")stop();else initialRead();}
function clearScope(): void { stop(); controller.clear(); selectedNames.value = {}; selectedModel.value=null;currentModels.value=[];historicalModels.value=[];modelTotal.value=0;modelSearch.value="";modelsFailed.value=false;pickerOpen.value = null; searchDraft.value = ""; }
const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange((value) => { verification.value = value; if (value.pending || value.failed) { stop(); pickerOpen.value = null; } else initialRead(); });
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged);initialRead(); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); clearScope(); });

const charts = computed(() => {
  const value = data.value;
  if (!value) return [];
  return trendGroups.map(group => ({
    key: group.key,
    option: {
      animationDuration: 180, color: ["#111827", "#6b7280", "#9ca3af"],
      legend: { top: 0, left: 0, itemWidth: 14, itemHeight: 2, itemGap: 12, textStyle: { color: "#6b7280", fontSize: 11 } },
      tooltip: {
        trigger: "axis", renderMode: "html", confine: true, backgroundColor: "#ffffff", borderColor: "#e5e7eb", borderWidth: 1,
        padding: [10, 12], textStyle: { color: "#111827", fontSize: 12 }, extraCssText: "border-radius:6px;box-shadow:0 4px 12px rgb(0 0 0 / 0.06);",
        formatter: (params: unknown) => {
          const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
          const point = value.trend[items[0]?.dataIndex ?? -1];
          if (!point) return "";
          return statisticsTrendTooltip(timestamp(point.start_ms), group.metrics.map(metric => {
            const quantity = statisticsTokenMetric(point.totals, metric);
            const exact = trendValue(point.totals, metric);
            return { label: t(`selfStatistics.metrics.${metric}`), value: quantity ? formatTokenCount(quantity.known_sum, locale.value) ?? "0" : exact, detail: quantity && BigInt(quantity.known_sum) >= 1_000_000n ? `${!coverage.value || BigInt(quantity.unknown_samples) > 0n ? "≥" : ""}${integer(quantity.known_sum)}` : undefined };
          }));
        },
      },
      grid: { left: 8, right: 12, top: 52, bottom: 24, containLabel: true },
      xAxis: { type: "category", boundaryGap: false, data: value.trend.map(point => new Intl.DateTimeFormat(locale.value, {
        timeZone: value.timezone, ...(value.granularity === "DAY" ? { month: "2-digit", day: "2-digit" } : { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }),
      }).format(new Date(point.start_ms))), axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
      yAxis: { type: "value", min: 0, minInterval: group.key === "WALLET" ? 0 : 1, axisLabel: { color: "#6b7280", formatter: (amount: number) => group.key === "TOKENS" ? formatTokenCount(BigInt(Math.round(amount)), locale.value) ?? "0" : group.key === "REQUESTS" ? formatRequestCount(BigInt(Math.round(amount)), locale.value) ?? "0" : amount.toFixed(3) }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
      series: group.metrics.map((metric, index) => ({ name: t(`selfStatistics.metrics.${metric}`), type: "line", showSymbol: false, connectNulls: false,
        data: zeroFilledSeries(statisticsTrendSeries(value, metric)), lineStyle: { width: 2, type: index === 0 ? "solid" : index === 1 ? "dashed" : "dotted" } })),
    } satisfies EChartsOption,
  }));
});
</script>

<template>
  <div class="app-page" data-self-usage-statistics><div class="app-page-shell">
    <div v-if="!visible" role="status" class="py-10 text-center text-sm text-gray-500">{{ t("common.loading") }}</div>
    <template v-else>
      <div class="grid min-w-0 grid-cols-2 gap-3 border-b border-gray-100 pb-4 sm:grid-cols-3 xl:grid-cols-[repeat(4,minmax(0,1fr))_auto]" data-self-statistics-filters>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.period") }}</p><Select :model-value="state.preset" @update:model-value="controller.preset(String($event) as typeof state.preset)"><SelectTrigger class="w-full" data-self-statistics-period><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="preset in SELF_STATISTICS_PRESETS" :key="preset" :value="preset">{{ t(`selfStatistics.presets.${preset}`) }}</SelectItem></SelectGroup></SelectContent></Select></div>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.model") }}</p>
          <SelfRecordModelFilter v-model:open="modelOpen" v-model:search="modelSearch" :label="modelLabel" :options="modelOptions" :model-id="state.filters.model?.kind === 'PHYSICAL' ? state.filters.model.id : undefined" :logical-model-id="state.filters.model?.kind === 'LOGICAL' ? state.filters.model.id : undefined" :loading="modelsLoading" :has-more="historicalModels.length < modelTotal" data-self-filter="MODEL" @select="chooseModel" @search="loadModels()" @more="loadModels(false)">
            <SelfErrorNotice v-if="modelsFailed" context="query" :reason="modelReason" :title="t('selfStatistics.optionsFailed')" retry-read @retry="loadModels()" />
          </SelfRecordModelFilter>
        </div>
        <div v-for="picker in pickers" :key="picker.kind" class="min-w-0">
          <p class="mb-1 text-xs text-gray-500">{{ picker.label }}</p>
          <DropdownMenu :open="pickerOpen === picker.kind" :modal="false" @update:open="openPicker(picker.kind, $event)">
            <DropdownMenuTrigger as-child><Button variant="outline" class="w-full min-w-0 justify-between gap-2 px-3 font-normal" :aria-label="`${picker.label}: ${picker.value}`" :data-self-filter="picker.kind"><span class="truncate">{{ picker.value }}</span><ChevronsUpDown class="size-4 shrink-0 text-gray-400" /></Button></DropdownMenuTrigger>
            <DropdownMenuContent align="start" :collision-padding="12" class="w-80 max-w-[calc(100vw-2rem)]" data-self-statistics-options @open-auto-focus="focusPickerSearch($event, picker.kind)">
              <div class="flex flex-col gap-2 border-b border-gray-100 p-2">

                <form class="flex gap-2" @submit.prevent="searchOptions"><Input :id="`self-statistics-${picker.kind}-search`" v-model="searchDraft" :aria-label="t('selfStatistics.search')" :placeholder="t('selfStatistics.search')" maxlength="100" @keydown.stop @keydown.down.prevent="focusFirstOption" @keydown.esc.prevent="pickerOpen = null" /><Button type="submit" variant="outline" size="icon" :disabled="state.optionsLoading" :aria-label="t('selfStatistics.search')"><Search class="size-4" /></Button></form>
              </div>
              <SelfErrorNotice v-if="state.optionsFailed" context="query" :reason="state.optionsReason" :title="t('selfStatistics.optionsFailed')" retry-read @retry="controller.options()" />
              <DropdownMenuRadioGroup :model-value="selectedOption" @update:model-value="chooseOption(String($event))">
                <DropdownMenuRadioItem value="ALL">{{ t("selfStatistics.all") }}</DropdownMenuRadioItem>
                <DropdownMenuRadioItem v-for="option in pickerOptions" :key="option.value" :value="option.value" :data-self-option="option.value" class="whitespace-normal break-words">{{ option.label }}</DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
              <Button v-if="!state.optionsFailed && state.options.length < state.optionTotal" variant="ghost" size="sm" class="w-full" :disabled="state.optionsLoading" @click="controller.options(false)">{{ t("selfStatistics.more") }}</Button>
              <p v-if="state.optionsLoading" role="status" class="px-2 py-2 text-xs text-gray-500">{{ t("common.loading") }}</p>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        <div class="min-w-0"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.operation") }}</p><Select :model-value="state.filters.operation ?? 'ALL'" @update:model-value="controller.filters({ ...state.filters, operation: $event === 'ALL' ? undefined : String($event) as typeof state.filters.operation })"><SelectTrigger class="w-full" data-self-filter="OPERATION"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem value="ALL">{{ t('selfStatistics.all') }}</SelectItem><SelectItem v-for="operation in RECORD_OPERATIONS" :key="operation" :value="operation">{{ t(`selfStatistics.operations.${operation}`) }}</SelectItem></SelectGroup></SelectContent></Select></div>
        <div class="flex min-w-0 items-end justify-end gap-2" data-self-statistics-actions>
          <Button variant="ghost" size="sm" :disabled="!hasFilters" @click="resetFilters">{{ t("selfStatistics.reset") }}</Button>
          <HelpHint :label="t('selfStatistics.help')"><p>{{ t('selfStatistics.evidenceHelp') }}</p><template v-if="data"><p>{{ t('selfStatistics.asOf', { time: timestamp(data.as_of_ms) }) }}</p><p v-if="!coverage">{{ t('selfStatistics.building') }}</p><p>{{ t('statisticsV22.walletCoverage', {known:integer(data.totals.wallet.known_requests),unknown:integer(data.totals.wallet.unknown_requests),partial:integer(data.totals.wallet.partial_requests)}) }}</p><p>{{ t('statisticsV22.cacheSamples', {count:integer(data.totals.tokens.cache_ratio.valid_samples)}) }}</p></template></HelpHint>
        </div>
      </div>
      <SelfErrorNotice v-if="state.failed" context="query" :reason="state.failureReason" :title="t('selfStatistics.loadFailed')" retry-read @retry="controller.load" />
      <p v-if="state.loading && !data" role="status" class="py-10 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
      <template v-if="data">
        <dl class="grid min-w-0 grid-cols-2 gap-x-5 sm:grid-cols-3 xl:grid-cols-5" data-self-statistics-totals>
          <div v-for="item in summary" :key="item.key" class="flex min-w-0 items-center justify-between gap-2 border-b border-gray-100 py-2">
            <dt class="flex min-w-0 items-center gap-1 text-xs text-gray-500"><span>{{ item.label }}</span><HelpHint v-if="item.title" :label="item.label" :content="item.title" class="size-5" /></dt>
            <dd class="min-w-0 break-words text-right text-sm font-semibold tabular-nums"><TokenAmount v-if="'tokenValue' in item" :value="item.tokenValue" :partial="item.partial" /><span v-else>{{ item.value }}</span></dd>
          </div>
        </dl>
        <section class="relative min-w-0 border-b border-gray-100 pb-4" data-self-statistics-trend>
          <h2 class="text-base font-semibold">{{ t("selfStatistics.trend") }}</h2>
          <div class="mt-4 grid min-w-0 gap-5 xl:grid-cols-2 2xl:grid-cols-3">
            <section v-for="chart in charts" :key="chart.key" class="min-w-0" :data-self-statistics-chart="chart.key">
              <h3 class="mb-3 text-sm font-medium">{{ t(`selfStatistics.trends.${chart.key}`) }}<span v-if="chart.key === 'WALLET'" class="ml-1 text-xs font-normal text-gray-500">({{ data.totals.wallet.currency }})</span></h3>
              <div class="h-56 w-full min-w-0"><ECharts class="h-full w-full" :option="chart.option" /></div>
            </section>
          </div>
          <div class="sr-only left-0 top-0" data-self-statistics-trend-data>
            <Table><caption>{{ t("selfStatistics.trend") }}</caption><TableHeader><TableRow><TableHead>{{ t("selfStatistics.bucket") }}</TableHead><TableHead v-for="metric in trendMetrics" :key="metric">{{ t(`selfStatistics.metrics.${metric}`) }}</TableHead></TableRow></TableHeader>
              <TableBody><TableRow v-for="point in data.trend" :key="point.start_ms"><TableCell>{{ timestamp(point.start_ms) }}</TableCell><TableCell v-for="metric in trendMetrics" :key="metric">{{ trendValue(point.totals, metric) }}</TableCell></TableRow></TableBody>
            </Table>
          </div>
        </section>
        <section v-if="groups" class="min-w-0 space-y-3" data-self-statistics-groups>
          <div class="flex flex-wrap items-center justify-between gap-3"><h2 class="text-base font-semibold">{{ t(`selfStatistics.group.${state.grouping}`) }}</h2><Select :model-value="state.grouping" @update:model-value="controller.grouping(String($event) as SelfStatisticsGrouping)"><SelectTrigger class="w-40" :aria-label="t('selfStatistics.grouping')" data-self-statistics-grouping><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="kind in groupingKinds" :key="kind" :value="kind">{{ t(`selfStatistics.group.${kind}`) }}</SelectItem></SelectGroup></SelectContent></Select></div>
          <p v-if="groups.total === 0" class="py-8 text-center text-sm text-gray-500">{{ t("selfStatistics.empty") }}</p>
          <template v-else>
            <div class="divide-y divide-gray-100 md:hidden"><div v-for="group in groups.items" :key="statisticsGroupKey(group)" class="py-3"><h3 class="break-words text-sm font-medium">{{ groupName(group) }}</h3><dl class="mt-2 grid grid-cols-2 gap-x-4 gap-y-2 text-xs"><div><dt class="text-gray-500">{{ t("selfStatistics.requests.total") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.total) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.metrics.TOKENS") }}</dt><dd class="mt-1 break-all tabular-nums"><TokenAmount :value="BigInt(statisticsTokenTotal(group.totals).known_samples) > 0n || BigInt(group.totals.requests.total) === 0n ? statisticsTokenTotal(group.totals).known_sum : null" :partial="!coverage || BigInt(statisticsTokenTotal(group.totals).unknown_samples) > 0n" /></dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.success") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.success) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.cancelled") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.cancelled) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.failed") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.failed) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.wallet") }}</dt><dd class="mt-1 break-all tabular-nums">{{ wallet(group.totals, false) }}</dd></div></dl></div></div>
            <div class="hidden overflow-hidden border border-gray-200 md:block"><Table scroll><TableHeader><TableRow class="bg-gray-50/80"><TableHead>{{ t("selfStatistics.model") }}</TableHead><TableHead>{{ t("selfStatistics.requests.total") }}</TableHead><TableHead>{{ t("selfStatistics.requests.success") }}</TableHead><TableHead>{{ t("selfStatistics.requests.failed") }}</TableHead><TableHead>{{ t("selfStatistics.requests.cancelled") }}</TableHead><TableHead>{{ t("selfStatistics.metrics.TOKENS") }}</TableHead><TableHead>{{ t("selfStatistics.wallet") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="group in groups.items" :key="statisticsGroupKey(group)"><TableCell class="max-w-64 break-words font-medium">{{ groupName(group) }}</TableCell><TableCell>{{ count(group.totals.requests.total) }}</TableCell><TableCell>{{ count(group.totals.requests.success) }}</TableCell><TableCell>{{ count(group.totals.requests.failed) }}</TableCell><TableCell>{{ count(group.totals.requests.cancelled) }}</TableCell><TableCell class="break-all tabular-nums"><TokenAmount :value="BigInt(statisticsTokenTotal(group.totals).known_samples) > 0n || BigInt(group.totals.requests.total) === 0n ? statisticsTokenTotal(group.totals).known_sum : null" :partial="!coverage || BigInt(statisticsTokenTotal(group.totals).unknown_samples) > 0n" /></TableCell><TableCell class="break-all tabular-nums">{{ wallet(group.totals, false) }}</TableCell></TableRow></TableBody></Table></div>
            <Pagination data-self-statistics-pagination v-if="groups.total > groups.limit" v-slot="{ page: current }" :total="groups.total" :items-per-page="groups.limit" :page="groups.offset / groups.limit + 1" :disabled="state.loading" :sibling-count="1" show-edges @update:page="controller.page"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent></Pagination>
          </template>
        </section>
      </template>
    </template>
  </div></div>
</template>
