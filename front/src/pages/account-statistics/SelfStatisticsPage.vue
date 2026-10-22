<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useRouter } from "vue-router";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import StatsStrip from "@/components/StatsStrip.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Sheet, SheetContent, SheetHeader, SheetTitle } from "@/components/ui/sheet";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useAppI18n } from "@/i18n";
import { RouteName } from "@/router/route-names";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfStatisticsContext, getSelfUsageStatistics } from "@/services/selfStatistics";
import { beginPageMeasurement } from "@/services/performance";
import { createInitialRead } from "@/services/initialRead";
import { Loader2, RefreshCw } from "lucide-vue-next";
import { SELF_STATISTICS_PRESETS, type SelfStatisticsGroup, type SelfStatisticsGrouping, type SelfStatisticsOption, type SelfStatisticsOptionKind, type SelfStatisticsTotals } from "@/services/types/selfStatistics";
import { outputRateText } from "@/utils/operationsStatisticsPresentation";
import { formatIntegerString } from "@/utils/exactAmounts";
import { createSelfStatisticsState } from "./statisticsState";
import { statisticsCacheRatio, statisticsGroupKey, statisticsRecordQuery, statisticsTokenText, statisticsTokenTotal, statisticsTrendSeries, statisticsWalletText, type SelfStatisticsMetric } from "./statisticsPresentation";

const { t, locale } = useAppI18n();
const router = useRouter();
const revision = ref(0);
const verification = ref(accountVerificationState());
const controller = createSelfStatisticsState({ usage: getSelfUsageStatistics, context: getSelfStatisticsContext,
  beginMeasurement: () => beginPageMeasurement("SELF_STATISTICS"),
  generation: currentAccountGeneration, blocked: () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible" }, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const data = computed(() => visible.value ? state.value.value : null);
const groups = computed(() => data.value ? (state.value.grouping === "PHYSICAL" ? data.value.physical : data.value.logical) : null);
const metric = ref<SelfStatisticsMetric>("REQUESTS");
const metrics: SelfStatisticsMetric[] = ["REQUESTS", "SUCCESS", "FAILED", "TOKENS", "WALLET"];
const groupingKinds: SelfStatisticsGrouping[] = ["PHYSICAL", "LOGICAL"];
const pickerOpen = ref(false);
const modelKind = ref<SelfStatisticsGrouping>("PHYSICAL");
const searchDraft = ref("");
const selectedNames = ref<Record<string, string>>({});

function timestamp(value: number): string { return new Intl.DateTimeFormat(locale.value, { timeZone: data.value?.timezone, dateStyle: "short", timeStyle: "medium" }).format(new Date(value)); }
const integer = (value: number | string) => formatIntegerString(String(value), locale.value) ?? t("selfStatistics.unknown");
const rates = computed(() => data.value ? (['generation_output_rate', 'end_to_end_output_rate'] as const).map(key => ({key, rate:data.value!.totals[key], text:outputRateText(data.value!.totals[key],locale.value)})) : []);
const coverage = computed(() => data.value?.query_complete ?? false);
function count(value: number | string): string { return `${coverage.value ? "" : "≥"}${integer(value)}`; }
function token(value: SelfStatisticsTotals["tokens"]["input"], totals: SelfStatisticsTotals): string {
  return statisticsTokenText(value, totals.requests.total, coverage.value, t("selfStatistics.unknown"), locale.value);
}
function wallet(totals: SelfStatisticsTotals): string { return statisticsWalletText(totals, coverage.value, t("selfStatistics.unknown")); }
function trendValue(totals: SelfStatisticsTotals): string {
  if (metric.value === "WALLET") return wallet(totals);
  if (metric.value === "TOKENS") return token(statisticsTokenTotal(totals), totals);
  return count(totals.requests[metric.value === "REQUESTS" ? "total" : metric.value === "SUCCESS" ? "success" : "failed"]);
}
function groupName(group: SelfStatisticsGroup): string {
  if (group.kind === "PHYSICAL_DIRECT") return t("selfStatistics.direct");
  return group.name ?? t("selfStatistics.unknownModel");
}
const summary = computed(() => {
  const value = data.value?.totals;
  if (!value) return [];
  return [
    ...(["total", "success", "failed", "cancelled"] as const).map((key) => ({ key, label: t(`selfStatistics.requests.${key}`), value: count(value.requests[key]) })),
    ...(["input", "uncached_input", "cache_write_input", "cache_read_input", "output"] as const).map((key) => ({ key, label: t(`selfStatistics.tokens.${key}`), value: token(value.tokens[key], value) })),
    { key: "wallet", label: t("selfStatistics.wallet"), value: wallet(value) },
    ...(coverage.value && statisticsCacheRatio(value) !== null ? [{ key: "ratio", label: t("selfStatistics.cacheRatio"), value: statisticsCacheRatio(value)! }] : []),
  ];
});
const modelLabel = computed(() => { const model = state.value.filters.model; return model ? selectedNames.value[`${model.kind}:${model.id}`] ?? t("selfStatistics.selectedModel") : t("selfStatistics.all"); });
const keyLabel = computed(() => state.value.filters.api_key_id ? selectedNames.value[`API_KEY:${state.value.filters.api_key_id}`] ?? t("selfStatistics.selectedKey") : t("selfStatistics.all"));
const operationLabel = computed(() => state.value.filters.operation ? t(`selfStatistics.operations.${state.value.filters.operation}`) : t("selfStatistics.all"));
const selectedOption = computed(() => {
  const kind = state.value.optionKind;
  if (kind === "API_KEY") return state.value.filters.api_key_id ?? "ALL";
  if (kind === "OPERATION") return state.value.filters.operation ?? "ALL";
  return state.value.filters.model?.kind === kind ? state.value.filters.model.id : "ALL";
});
function optionValue(option: SelfStatisticsOption): string { return "id" in option ? option.id : option.operation; }
function optionLabel(option: SelfStatisticsOption): string { return option.kind === "OPERATION" ? t(`selfStatistics.operations.${option.operation}`) : option.name; }
const pickerOptions = computed(() => {
  const items = state.value.options.map((item) => ({ value: optionValue(item), label: optionLabel(item) }));
  if (selectedOption.value !== "ALL" && !items.some((item) => item.value === selectedOption.value)) {
    items.unshift({ value: selectedOption.value, label: state.value.optionKind === "API_KEY" ? keyLabel.value : state.value.optionKind === "OPERATION" ? operationLabel.value : modelLabel.value });
  }
  return items;
});
function openPicker(kind: SelfStatisticsOptionKind): void { searchDraft.value = ""; pickerOpen.value = true; void controller.optionKind(kind); }
function chooseModelKind(value: string): void { modelKind.value = value as SelfStatisticsGrouping; searchDraft.value = ""; void controller.optionKind(modelKind.value); }
function searchOptions(): void { controller.state.optionSearch = searchDraft.value; void controller.options(); }
function chooseOption(value: string): void {
  const next = { ...state.value.filters }; const kind = state.value.optionKind;
  const option = state.value.options.find((item) => optionValue(item) === value);
  if (option && "id" in option) selectedNames.value[`${option.kind}:${option.id}`] = option.name;
  if (kind === "API_KEY") next.api_key_id = value === "ALL" ? undefined : value;
  else if (kind === "OPERATION") next.operation = value === "ALL" ? undefined : value as typeof next.operation;
  else next.model = value === "ALL" ? undefined : { kind, id: value };
  pickerOpen.value = false; void controller.filters(next);
}
function records(): void { if (data.value) void router.push({ name: RouteName.SelfRecords, query: { ...statisticsRecordQuery(data.value, state.value.filters), model_label: modelLabel.value, key_label: keyLabel.value } }); }
function resetFilters(): void { selectedNames.value = {}; modelKind.value = "PHYSICAL"; void controller.filters({}); }
function stop(): void {controller.pause();}
const initialRead=createInitialRead(controller.load,()=>!visible.value||document.visibilityState!=="visible");
function visibilityChanged(): void {if(document.visibilityState!=="visible")stop();else initialRead();}
function clearScope(): void { stop(); controller.clear(); selectedNames.value = {}; modelKind.value = "PHYSICAL"; metric.value = "REQUESTS"; pickerOpen.value = false; searchDraft.value = ""; }
const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange((value) => { verification.value = value; if (value.pending || value.failed) { stop(); pickerOpen.value = false; } else initialRead(); });
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged);initialRead(); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); clearScope(); });

const chart = computed<EChartsOption>(() => {
  const value = data.value; if (!value) return {};
  return { animationDuration: 180, color: ["#374151"],
    tooltip: { trigger: "axis", renderMode: "richText", formatter: (params: unknown) => {
      const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
      const point = value.trend[items[0]?.dataIndex ?? -1];
      return point ? `${point.local_start} · UTC${point.utc_offset_seconds >= 0 ? "+" : ""}${point.utc_offset_seconds / 3600}\n${t(`selfStatistics.metrics.${metric.value}`)}: ${trendValue(point.totals)}` : "";
    } },
    grid: { left: 8, right: 12, top: 14, bottom: 24, containLabel: true },
    xAxis: { type: "category", boundaryGap: false, data: value.trend.map((point) => new Intl.DateTimeFormat(locale.value, {
      timeZone: value.timezone, ...(value.granularity === "DAY" ? { month: "2-digit", day: "2-digit" } : { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }),
    }).format(new Date(point.start_ms))), axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
    yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280" }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
    series: [{ type: "line", showSymbol: false, connectNulls: false, data: statisticsTrendSeries(value, metric.value), lineStyle: { width: 2 } }],
  };
});
</script>

<template>
  <div class="app-page" data-self-usage-statistics><div class="app-page-shell space-y-6">
    <div v-if="!visible" role="status" class="py-10 text-center text-sm text-gray-500">{{ t("common.loading") }}</div>
    <template v-else>
      <div class="flex flex-wrap items-end gap-3">
        <Button variant="outline" size="sm" :disabled="state.loading" data-self-refresh @click="controller.load"><Loader2 v-if="state.loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button>
        <div class="w-full sm:w-44"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.period") }}</p><Select :model-value="state.preset" @update:model-value="controller.preset(String($event) as typeof state.preset)"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="preset in SELF_STATISTICS_PRESETS" :key="preset" :value="preset">{{ t(`selfStatistics.presets.${preset}`) }}</SelectItem></SelectContent></Select></div>
        <div class="w-full sm:w-44"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.grouping") }}</p><Select :model-value="state.grouping" @update:model-value="controller.grouping(String($event) as SelfStatisticsGrouping)"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="kind in groupingKinds" :key="kind" :value="kind">{{ t(`selfStatistics.group.${kind}`) }}</SelectItem></SelectContent></Select></div>
        <Button variant="outline" class="max-w-full" @click="openPicker(modelKind)"><span class="truncate">{{ t("selfStatistics.model") }}: {{ modelLabel }}</span></Button>
        <Button variant="outline" class="max-w-full" @click="openPicker('API_KEY')"><span class="truncate">{{ t("selfStatistics.key") }}: {{ keyLabel }}</span></Button>
        <Button variant="outline" class="max-w-full" @click="openPicker('OPERATION')"><span class="truncate">{{ t("selfStatistics.operation") }}: {{ operationLabel }}</span></Button>
        <Button v-if="state.filters.model || state.filters.api_key_id || state.filters.operation" variant="ghost" @click="resetFilters">{{ t("selfStatistics.reset") }}</Button>
      </div>
      <SelfErrorNotice v-if="state.failed" context="query" :reason="state.failureReason" :title="t('selfStatistics.loadFailed')" retry-read @retry="controller.load" />
      <p v-if="state.loading && !data" role="status" class="py-10 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
      <template v-if="data">
        <div class="flex flex-wrap items-center justify-between gap-3 text-xs text-gray-500"><div class="space-y-1"><p>{{ data.timezone }} · {{ data.query_complete ? t("homeStats.factQueryComplete") : "" }}</p><p>{{ t("selfStatistics.asOf", { time: timestamp(data.as_of_ms) }) }}</p></div><div class="flex items-center gap-2"><Popover><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("selfStatistics.help") }}</Button></PopoverTrigger><PopoverContent class="w-80 text-sm text-gray-600">{{ t("selfStatistics.evidenceHelp") }}</PopoverContent></Popover><Button variant="outline" size="sm" :disabled="state.loading" @click="records">{{ t("selfStatistics.records") }}</Button></div></div>
        <p v-if="!coverage" role="status" class="text-sm text-gray-600">{{ t("selfStatistics.building") }}</p>
        <StatsStrip :items="summary" :loading-text="t('common.loading')" grid-class="grid-cols-2 sm:grid-cols-3 xl:grid-cols-6" data-self-statistics-totals />
        <section class="grid gap-4 border-b border-gray-100 pb-5 sm:grid-cols-2" data-self-output-rates><div v-for="rate in rates" :key="rate.key" class="text-xs"><h3 class="font-semibold">{{ t(`statisticsV22.rates.${rate.key}`) }}</h3><p class="mt-1 font-mono">{{ rate.text === null ? t('selfStatistics.unknown') : `${rate.key === 'end_to_end_output_rate' ? '≈' : ''}${rate.text} Token/s` }}</p><p class="mt-1 text-gray-500">{{ t(`statisticsV22.rateDefinitions.${rate.key}`) }}</p><p class="mt-1 text-gray-500">{{ t('operationsStatistics.samples', {valid:integer(rate.rate.valid_samples),missing:integer(rate.rate.missing_samples),na:integer(rate.rate.not_applicable_samples)}) }}</p></div></section>
        <p class="text-xs text-gray-500">{{ t('statisticsV22.walletCoverage', {known:integer(data.totals.wallet.known_requests),unknown:integer(data.totals.wallet.unknown_requests),partial:integer(data.totals.wallet.partial_requests)}) }} · {{ t('statisticsV22.cacheSamples', {count:integer(data.totals.tokens.cache_ratio.valid_samples)}) }}</p>
        <section class="min-w-0 border-b border-gray-100 pb-5"><div class="flex flex-wrap items-center justify-between gap-3"><h2 class="text-base font-semibold">{{ t("selfStatistics.trend") }}</h2><Select v-model="metric"><SelectTrigger class="w-44"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="item in metrics" :key="item" :value="item">{{ t(`selfStatistics.metrics.${item}`) }}</SelectItem></SelectContent></Select></div><div class="mt-3 h-56 w-full min-w-0"><ECharts class="h-full w-full" :option="chart" /></div><Table class="sr-only"><caption>{{ t("selfStatistics.trend") }}</caption><TableHeader><TableRow><TableHead>{{ t("selfStatistics.bucket") }}</TableHead><TableHead>{{ t(`selfStatistics.metrics.${metric}`) }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="point in data.trend" :key="point.start_ms"><TableCell>{{ point.local_start }} · UTC{{ point.utc_offset_seconds >= 0 ? '+' : '' }}{{ point.utc_offset_seconds / 3600 }}</TableCell><TableCell>{{ trendValue(point.totals) }}</TableCell></TableRow></TableBody></Table></section>
        <section v-if="groups" class="min-w-0 space-y-3" data-self-statistics-groups>
          <h2 class="text-base font-semibold">{{ t(`selfStatistics.group.${state.grouping}`) }}</h2>
          <p v-if="groups.total === 0" class="py-8 text-center text-sm text-gray-500">{{ t("selfStatistics.empty") }}</p>
          <template v-else>
            <div class="divide-y divide-gray-100 md:hidden"><div v-for="group in groups.items" :key="statisticsGroupKey(group)" class="py-3"><h3 class="break-words text-sm font-medium">{{ groupName(group) }}</h3><dl class="mt-2 grid grid-cols-2 gap-x-4 gap-y-2 text-xs"><div><dt class="text-gray-500">{{ t("selfStatistics.requests.total") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.total) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.metrics.TOKENS") }}</dt><dd class="mt-1 break-all tabular-nums">{{ token(statisticsTokenTotal(group.totals), group.totals) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.success") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.success) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.cancelled") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.cancelled) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.requests.failed") }}</dt><dd class="mt-1 tabular-nums">{{ count(group.totals.requests.failed) }}</dd></div><div><dt class="text-gray-500">{{ t("selfStatistics.wallet") }}</dt><dd class="mt-1 break-all tabular-nums">{{ wallet(group.totals) }}</dd></div></dl></div></div>
            <div class="hidden overflow-hidden rounded-lg border border-gray-200 md:block"><Table scroll><TableHeader><TableRow class="bg-gray-50/80"><TableHead>{{ t("selfStatistics.model") }}</TableHead><TableHead>{{ t("selfStatistics.requests.total") }}</TableHead><TableHead>{{ t("selfStatistics.requests.success") }}</TableHead><TableHead>{{ t("selfStatistics.requests.failed") }}</TableHead><TableHead>{{ t("selfStatistics.requests.cancelled") }}</TableHead><TableHead>{{ t("selfStatistics.metrics.TOKENS") }}</TableHead><TableHead>{{ t("selfStatistics.wallet") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="group in groups.items" :key="statisticsGroupKey(group)"><TableCell class="max-w-64 break-words font-medium">{{ groupName(group) }}</TableCell><TableCell>{{ count(group.totals.requests.total) }}</TableCell><TableCell>{{ count(group.totals.requests.success) }}</TableCell><TableCell>{{ count(group.totals.requests.failed) }}</TableCell><TableCell>{{ count(group.totals.requests.cancelled) }}</TableCell><TableCell class="break-all tabular-nums">{{ token(statisticsTokenTotal(group.totals), group.totals) }}</TableCell><TableCell class="break-all tabular-nums">{{ wallet(group.totals) }}</TableCell></TableRow></TableBody></Table></div>
            <Pagination v-slot="{ page: current }" :total="groups.total" :items-per-page="groups.limit" :page="groups.offset / groups.limit + 1" :disabled="state.loading" :sibling-count="1" show-edges @update:page="controller.page"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent></Pagination>
          </template>
        </section>
      </template>
    </template>
    <Sheet :open="pickerOpen && visible" @update:open="pickerOpen = $event"><SheetContent side="right" class="w-full gap-0 overflow-hidden p-0 sm:max-w-lg"><SheetHeader class="border-b border-gray-100 px-4 py-4"><SheetTitle>{{ t("selfStatistics.filter") }}</SheetTitle></SheetHeader><div class="min-h-0 flex-1 space-y-4 overflow-y-auto p-4">
      <div v-if="state.optionKind === 'PHYSICAL' || state.optionKind === 'LOGICAL'"><p class="mb-1 text-xs text-gray-500">{{ t("selfStatistics.modelType") }}</p><Select :model-value="modelKind" @update:model-value="chooseModelKind(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="kind in groupingKinds" :key="kind" :value="kind">{{ t(`selfStatistics.group.${kind}`) }}</SelectItem></SelectContent></Select></div>
      <div class="flex gap-2"><Input v-model="searchDraft" :aria-label="t('selfStatistics.search')" :placeholder="t('selfStatistics.search')" maxlength="100" @keydown.enter="searchOptions" /><Button variant="outline" :disabled="state.optionsLoading" @click="searchOptions">{{ t("selfStatistics.search") }}</Button></div>
      <SelfErrorNotice v-if="state.optionsFailed" context="query" :reason="state.optionsReason" :title="t('selfStatistics.optionsFailed')" retry-read @retry="controller.options()" />
      <Select :model-value="selectedOption" @update:model-value="chooseOption(String($event))"><SelectTrigger class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfStatistics.all") }}</SelectItem><SelectItem v-for="option in pickerOptions" :key="option.value" :value="option.value">{{ option.label }}</SelectItem></SelectContent></Select>
      <Button v-if="!state.optionsFailed && state.options.length < state.optionTotal" variant="outline" :disabled="state.optionsLoading" @click="controller.options(false)">{{ t("selfStatistics.more") }}</Button><p v-if="state.optionsLoading" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
    </div></SheetContent></Sheet>
  </div></div>
</template>
