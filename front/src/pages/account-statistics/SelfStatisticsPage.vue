<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { ChevronsUpDown, Loader2, Search } from "lucide-vue-next";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import SelfRecordModelFilter from "@/pages/account-record/SelfRecordModelFilter.vue";
import { RECORD_OPERATIONS, recordOptionLabel } from "@/pages/account-record/recordState";
import SelfStatisticsRangePicker from "./SelfStatisticsRangePicker.vue";
import SelfStatisticsModels from "./SelfStatisticsModels.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfCurrent, getSelfModelsStatistics, getSelfPrevious, getSelfStatisticsContext, resolveSelfStatistics } from "@/services/selfStatistics";
import { listSelfRecordOptions } from "@/services/selfRecords";
import { beginPageMeasurement } from "@/services/performance";
import type { SelfRecordOption } from "@/services/types/selfRecords";
import type { SelfStatisticsFilters, SelfStatisticsModels as SelfStatisticsModelsData, SelfStatisticsOperation, SelfStatisticsTimeSelection, SelfStatisticsTrendPoint } from "@/services/types/selfStatistics";
import type { PersonalReadValue } from "../personalRead";
import { formatIntegerString, formatRequestCount, formatSeconds, formatTokenCount } from "@/utils/exactAmounts";
import { outputRateText } from "@/utils/operationsStatisticsPresentation";
import { personalCacheRatio, personalSuccessRate, personalTokenValue, personalWalletText } from "../personalStatisticsPresentation";
import { createSelfAnalysisState } from "./statisticsState";
import {
  ANALYSIS_TREND_COLORS,
  analysisComparison,
  analysisRequestKey,
  analysisTrendQuantity,
  analysisTrendSeries,
  analysisUtcOffset,
  type AnalysisTrendMetric,
} from "./analysisPresentation";
import { statisticsTimestamp, statisticsTrendTooltip } from "./statisticsPresentation";

const { t, locale } = useAppI18n();
const route = useRoute();
const router = useRouter();
const revision = ref(0);
const verification = ref(accountVerificationState());
const modelOpen = ref(false);
const modelSearch = ref("");
const keyOpen = ref(false);
const searchDraft = ref("");
const selectedModel = ref<SelfRecordOption | null>(null);
const selectedNames = ref<Record<string, string>>({});

const readBlocked = () => verification.value.pending || verification.value.failed || document.visibilityState !== "visible";
const urlSignature = (query: Record<string, unknown>) => JSON.stringify(Object.entries(query).sort(([a], [b]) => a.localeCompare(b)));
const controller = createSelfAnalysisState(
  {
    resolve: resolveSelfStatistics,
    current: getSelfCurrent,
    previous: getSelfPrevious,
    models: getSelfModelsStatistics,
    keys: getSelfStatisticsContext,
    modelOptions: listSelfRecordOptions,
    generation: currentAccountGeneration,
    blocked: readBlocked,
    beginMeasurement: () => beginPageMeasurement("SELF_STATISTICS"),
    writeUrl(query, mode) {
      if (urlSignature(route.query) !== urlSignature(query)) void router[mode]({ query });
    },
  },
  () => {
    revision.value++;
  },
);
const state = computed(() => {
  revision.value;
  return { ...controller.state, models: { ...controller.state.models } };
});
const query = computed(() => {
  revision.value;
  return { ...controller.query() };
});
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const data = computed(() => (visible.value ? state.value.current.data : null));
const resolved = computed(() => (visible.value ? state.value.resolution.data : null));
const previous = computed(() => (visible.value ? state.value.previous.data : null));
const coreLoading = computed(
  () => !data.value && (!visible.value || (state.value.current.status !== "failure" && state.value.resolution.status !== "failure")),
);
const modelsBlock = computed<PersonalReadValue<SelfStatisticsModelsData>>(() =>
  visible.value ? state.value.models : { status: "loading", data: null, reason: "UNAVAILABLE" },
);
const hasFilters = computed(() => Boolean(query.value.filters.model || query.value.filters.api_key_id || query.value.filters.operation));

const modelOptions = computed(() => {
  const items = state.value.modelOptions.data?.items ?? [];
  return selectedModel.value && !items.some((item) => item.kind === selectedModel.value!.kind && item.id === selectedModel.value!.id)
    ? [...items, selectedModel.value]
    : items;
});
const modelLabel = computed(() => {
  const model = query.value.filters.model;
  const option = modelOptions.value.find((entry) => entry.kind === model?.kind && entry.id === model.id);
  return model ? (option ? recordOptionLabel(option) : t("selfStatistics.selectedModel")) : t("selfStatistics.all");
});
const keyLabel = computed(() => {
  const id = query.value.filters.api_key_id;
  const option = state.value.keys.data?.items.find((entry) => "id" in entry && entry.id === id);
  return id ? selectedNames.value[id] ?? option?.name ?? t("selfStatistics.selectedKey") : t("selfStatistics.all");
});
const pickerOptions = computed(() => {
  const items = state.value.keys.data?.items.filter((option) => option.kind === "API_KEY") ?? [];
  const selected = query.value.filters.api_key_id;
  return selected && !items.some((option) => "id" in option && option.id === selected)
    ? [{ kind: "API_KEY" as const, id: selected, name: keyLabel.value }, ...items]
    : items;
});

function filters(next: SelfStatisticsFilters) {
  controller.business(query.value.time, next);
}
function chooseTime(time: SelfStatisticsTimeSelection) {
  controller.business(time, query.value.filters);
}
function openModel(open: boolean) {
  modelOpen.value = open;
  if (!open) controller.closeOptions("models");
  else if (state.value.modelOptions.status === "idle" || state.value.modelOptions.status === "interrupted") {
    controller.options("models", modelSearch.value);
  }
}
function loadModels(reset = true) {
  controller.options("models", modelSearch.value, !reset);
}
function chooseModel(option: SelfRecordOption | null) {
  selectedModel.value = option;
  openModel(false);
  filters({ ...query.value.filters, model: option ? { kind: option.kind, id: option.id } : undefined });
}
function openKey(open: boolean) {
  keyOpen.value = open;
  if (!open) controller.closeOptions("keys");
  else if (state.value.keys.status === "idle" || state.value.keys.status === "interrupted") {
    controller.options("keys", searchDraft.value);
  }
}
function chooseKey(value: string) {
  const option = state.value.keys.data?.items.find((entry) => "id" in entry && entry.id === value);
  if (option) selectedNames.value[value] = option.name;
  openKey(false);
  filters({ ...query.value.filters, api_key_id: value === "ALL" ? undefined : value });
}
function focusKeySearch(event: Event) {
  event.preventDefault();
  void nextTick(() => document.getElementById("self-statistics-API_KEY-search")?.focus());
}
function focusFirstOption() {
  document.querySelector<HTMLElement>("[data-self-statistics-options] [role=menuitemradio]")?.focus();
}
function resetFilters() {
  selectedModel.value = null;
  selectedNames.value = {};
  filters({});
}
function stop() {
  controller.pause();
  openModel(false);
  openKey(false);
}
function clearScope() {
  stop();
  controller.clear();
  selectedModel.value = null;
  selectedNames.value = {};
  modelSearch.value = "";
  searchDraft.value = "";
}
function visibilityChanged() {
  if (document.visibilityState !== "visible") stop();
  else controller.resume();
}

const stopScope = onAccountScopeChange(clearScope);
const stopVerification = onAccountVerificationChange((value) => {
  verification.value = value;
  if (value.pending || value.failed) stop();
  else controller.resume();
});
watch(
  () => route.query,
  (value) => controller.restoreUrl(value),
);
onMounted(() => {
  document.addEventListener("visibilitychange", visibilityChanged);
  controller.restoreUrl(route.query, true);
});
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", visibilityChanged);
  stopScope();
  stopVerification();
  stop();
});

const integer = (value: string | number) => formatIntegerString(String(value), locale.value) ?? "/";
const timestamp = (value: number) => statisticsTimestamp(value, resolved.value?.timezone ?? data.value?.timezone ?? "UTC");
const count = (value: string) => (data.value?.query_complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfStatistics.unknown"));
const changes = computed(() =>
  data.value && previous.value ? analysisComparison(data.value.summary, previous.value.summary, data.value.query_complete, previous.value.query_complete) : null,
);
const calendarAdjusted = computed(() =>
  Boolean(
    resolved.value &&
      (resolved.value.adjustments.ambiguous_offset_resolved ||
        resolved.value.adjustments.nonexistent_time_shifted ||
        resolved.value.adjustments.end_clamped_to_period),
  ),
);

const summary = computed(() => {
  const current = data.value;
  const value = current?.summary;
  const token = value ? personalTokenValue(value.total_tokens, value.request_count, current!.query_complete) : null;
  const rate = value ? personalSuccessRate(value.success_count, value.request_count, current!.query_complete) : null;
  return [
    { key: "requests", label: t("selfStatistics.requests.total"), value: value ? count(value.request_count) : "/", change: changes.value?.requests },
    { key: "tokens", label: t("selfStatistics.metrics.TOKENS"), value: t("selfStatistics.unknown"), token, change: changes.value?.tokens },
    {
      key: "wallet",
      label: t("selfStatistics.wallet"),
      value: value ? personalWalletText(value.wallet, current!.query_complete, t("selfStatistics.unknown")) : "/",
      change: changes.value?.wallet,
    },
    {
      key: "success",
      label: t("selfStatistics.successRate"),
      value: value ? rate ?? t(current!.query_complete ? "selfStatistics.noRequests" : "selfStatistics.unknown") : "/",
      change: changes.value?.success,
    },
  ];
});

const requestOutcomeDots: Record<"success" | "error" | "cancelled", string> = {
  success: "bg-emerald-500",
  error: "bg-red-500",
  cancelled: "bg-amber-500",
};

const tokenKeys = ["input", "output", "uncached_input", "cache_read_input", "cache_write_input"] as const;
const tokenRows = computed(() => {
  const value = data.value;
  if (!value) return [];
  return tokenKeys.map((key) => {
    const quantity = value.tokens[key];
    const absentCacheWrite = key === "cache_write_input" && value.query_complete && BigInt(quantity.known_samples) === 0n && BigInt(quantity.unknown_samples) === 0n;
    return {
      key,
      label: t(`selfStatistics.tokens.${key}`),
      ...(absentCacheWrite ? { value: "0", partial: false } : personalTokenValue(quantity, value.summary.request_count, value.query_complete)),
    };
  });
});

const cacheRatio = computed(() => (data.value ? personalCacheRatio(data.value.tokens.cache_ratio, data.value.query_complete) : null));

const performanceRows = computed(() => {
  const value = data.value;
  if (!value?.query_complete) return [];
  const p = value.performance;
  const rows: Array<{ key: string; label: string; text: string; hint: string }> = [];
  for (const key of ["ttft", "duration"] as const) {
    const ratio = p[key === "ttft" ? "average_ttft_ms" : "average_duration_ms"];
    const text = ratio ? formatSeconds(ratio.numerator, ratio.denominator) : null;
    if (text !== null) {
      rows.push({
        key,
        label: t(`selfStatistics.performance.${key}`),
        text: `${text} s`,
        hint: t(`selfStatistics.performance.${key}Help`, { count: integer(p[key === "ttft" ? "ttft_samples" : "duration_samples"]) }),
      });
    }
  }
  for (const key of ["generation_output_rate", "end_to_end_output_rate"] as const) {
    const rate = p[key];
    const text = outputRateText(rate, locale.value);
    if (text !== null) {
      rows.push({
        key,
        label: t(`statisticsLabels.rates.${key}`),
        text: `${text} tok/s`,
        hint: `${t(`statisticsLabels.rateDefinitions.${key}`)} · ${t("operationsStatistics.samples", {
          valid: integer(rate.valid_samples),
          missing: integer(rate.missing_samples),
          na: integer(rate.not_applicable_samples),
        })}`,
      });
    }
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
  const labels =
    value?.trend.map((point) => {
      const time = trendTimestamp(point);
      return value.granularity === "DAY" ? time : time.slice(5, 16);
    }) ?? [];
  const varyingOffset = new Set(value?.trend.map((point) => point.utc_offset_seconds)).size > 1;
  const walletAxisFormat = new Intl.NumberFormat(locale.value, { maximumSignificantDigits: 6 });

  return trendCharts.map(({ kind, metrics }) => {
    const showLegend = metrics.length > 1;
    const option: EChartsOption = value
      ? {
          animationDuration: 180,
          color: metrics.map((metric) => ANALYSIS_TREND_COLORS[metric]),
          legend: {
            show: showLegend,
            top: 0,
            left: 0,
            icon: "circle",
            itemWidth: 7,
            itemHeight: 7,
            itemGap: 10,
            textStyle: { color: "#6b7280", fontSize: 11 },
          },
          tooltip: {
            trigger: "axis",
            renderMode: "html",
            confine: true,
            hideDelay: 0,
            transitionDuration: 0,
            backgroundColor: "#ffffff",
            borderColor: "#e5e7eb",
            borderWidth: 1,
            padding: [10, 12],
            extraCssText: "border-radius: 8px; box-shadow: 0 4px 12px rgba(17, 24, 39, 0.06);",
            textStyle: { color: "#111827" },
            axisPointer: {
              type: "line",
              lineStyle: { color: "#d1d5db", width: 1 },
            },
            formatter: (params: unknown) => {
              const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
              const point = value.trend[items[0]?.dataIndex ?? -1];
              if (!point) return "";
              const note = varyingOffset && value.granularity !== "DAY" ? `${value.timezone} · ${analysisUtcOffset(point.utc_offset_seconds)}` : "";
              return statisticsTrendTooltip(
                trendTimestamp(point),
                metrics.map((metric) => ({
                  label: t(`selfStatistics.metrics.${metric}`),
                  value: trendValue(point, metric),
                  color: ANALYSIS_TREND_COLORS[metric],
                })),
                note,
              );
            },
          },
          grid: {
            left: 4,
            right: 8,
            top: showLegend ? 34 : 12,
            bottom: 4,
            containLabel: true,
          },
          xAxis: {
            type: "category",
            boundaryGap: false,
            data: labels,
            axisLabel: { color: "#9ca3af", fontSize: 11, hideOverlap: true },
            axisLine: { lineStyle: { color: "#f3f4f6" } },
            axisTick: { show: false },
          },
          yAxis: {
            type: "value",
            min: 0,
            splitNumber: 4,
            minInterval: kind === "WALLET" ? 0 : 1,
            axisLabel: {
              color: "#9ca3af",
              fontSize: 11,
              formatter: (amount: number) =>
                kind === "TOKENS"
                  ? formatTokenCount(BigInt(Math.round(amount)), locale.value) ?? "0"
                  : kind === "REQUESTS"
                    ? formatRequestCount(BigInt(Math.round(amount)), locale.value) ?? "0"
                    : walletAxisFormat.format(amount),
            },
            splitLine: { lineStyle: { color: "#f3f4f6", type: "dashed" } },
          },
          series: metrics.map((metric) => {
            const values = analysisTrendSeries(value, metric);
            const color = ANALYSIS_TREND_COLORS[metric];
            return {
              name: t(`selfStatistics.metrics.${metric}`),
              type: "line",
              showSymbol: values.length === 1,
              symbol: "circle",
              symbolSize: 5,
              connectNulls: false,
              data: values,
              itemStyle: { color },
              lineStyle: { width: 1.75, color, type: "solid" },
              ...(metrics.length <= 2 ? { areaStyle: { color, opacity: 0.05 } } : {}),
            };
          }),
        }
      : {};
    return { kind, metrics, option };
  });
});

function hasRealChange(value: string | null | undefined): boolean {
  return Boolean(value && value !== "+0%");
}
</script>

<template>
  <div class="app-page" data-self-usage-statistics>
    <div class="app-page-shell">
      <span v-if="!visible" role="status" class="sr-only">{{ t('common.loading') }}</span>

      <!-- Compact Single-Row Filter Bar -->
      <div
        class="grid min-w-0 grid-cols-2 gap-2 border-b border-gray-100 pb-4 sm:flex sm:flex-wrap sm:items-center"
        data-self-statistics-filters
      >
        <div class="col-span-2 min-w-0 sm:w-auto sm:min-w-[11rem]">
          <SelfStatisticsRangePicker
            :time="query.time"
            :resolved="resolved"
            :resolve-today="controller.resolveToday"
            :disabled="!visible"
            @apply="chooseTime"
          />
        </div>

        <div class="min-w-0 sm:w-44 md:w-48">
          <SelfRecordModelFilter
            :open="visible && modelOpen"
            v-model:search="modelSearch"
            :prefix="t('selfStatistics.model')"
            :active="visible && Boolean(query.filters.model)"
            :label="visible ? modelLabel : t('selfStatistics.all')"
            :options="modelOptions"
            :model-id="query.filters.model?.kind === 'PHYSICAL' ? query.filters.model.id : undefined"
            :logical-model-id="query.filters.model?.kind === 'LOGICAL' ? query.filters.model.id : undefined"
            :loading="state.modelOptions.status === 'loading'"
            :has-more="(state.modelOptions.data?.nextOffset ?? 0) < (state.modelOptions.data?.total ?? 0)"
            :disabled="!visible"
            data-self-filter="MODEL"
            @update:open="openModel"
            @select="chooseModel"
            @search="loadModels()"
            @more="loadModels(false)"
          >
            <SelfErrorNotice
              v-if="state.modelOptions.status === 'failure'"
              context="query"
              :reason="state.modelOptions.reason"
              :title="t('selfStatistics.optionsFailed')"
              retry-read
              @retry="controller.retry('modelOptions')"
            />
          </SelfRecordModelFilter>
        </div>

        <div class="min-w-0 sm:w-44 md:w-48">
          <DropdownMenu :open="visible && keyOpen" :modal="false" @update:open="openKey">
            <DropdownMenuTrigger as-child>
              <Button
                variant="outline"
                class="w-full min-w-0 justify-between gap-2 px-3 font-normal transition-colors hover:bg-gray-50"
                :class="visible && query.filters.api_key_id ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white'"
                :disabled="!visible"
                :aria-label="`${t('selfStatistics.key')}: ${visible ? keyLabel : t('selfStatistics.all')}`"
                data-self-filter="API_KEY"
              >
                <span class="flex min-w-0 items-center gap-1.5">
                  <span class="shrink-0 text-xs text-gray-400">{{ t('selfStatistics.key') }}</span>
                  <span class="truncate" :class="visible && query.filters.api_key_id && 'font-medium text-gray-900'">
                    {{ visible ? keyLabel : t('selfStatistics.all') }}
                  </span>
                </span>
                <ChevronsUpDown class="size-3.5 shrink-0 text-gray-400" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align="start"
              :collision-padding="12"
              class="w-80 max-w-[calc(100vw-2rem)] overflow-hidden rounded-lg border-gray-200/90 bg-white p-0 shadow-sm"
              data-self-statistics-options
              @open-auto-focus="focusKeySearch"
            >
              <form
                class="flex items-center gap-1.5 border-b border-gray-100 bg-gray-50/60 p-2"
                @submit.prevent="controller.options('keys', searchDraft)"
              >
                <Input
                  id="self-statistics-API_KEY-search"
                  v-model="searchDraft"
                  class="h-8 bg-white text-xs"
                  :aria-label="t('selfStatistics.search')"
                  :placeholder="t('selfStatistics.search')"
                  maxlength="100"
                  @keydown.stop
                  @keydown.down.prevent="focusFirstOption"
                  @keydown.esc.prevent="openKey(false)"
                />
                <Button
                  type="submit"
                  variant="outline"
                  size="icon"
                  class="size-8 shrink-0 bg-white"
                  :disabled="state.keys.status === 'loading'"
                  :aria-label="t('selfStatistics.search')"
                >
                  <Search class="size-3.5" />
                </Button>
              </form>
              <div v-if="state.keys.status === 'failure'" class="px-2 pt-2">
                <SelfErrorNotice
                  context="query"
                  :reason="state.keys.reason"
                  :title="t('selfStatistics.optionsFailed')"
                  retry-read
                  @retry="controller.retry('keys')"
                />
              </div>
              <div class="max-h-64 overflow-y-auto p-1">
                <DropdownMenuRadioGroup
                  :model-value="query.filters.api_key_id ?? 'ALL'"
                  @update:model-value="chooseKey(String($event))"
                >
                  <DropdownMenuRadioItem value="ALL" class="rounded-md py-1.5 text-xs sm:text-sm">
                    {{ t('selfStatistics.all') }}
                  </DropdownMenuRadioItem>
                  <DropdownMenuRadioItem
                    v-for="option in pickerOptions"
                    :key="'id' in option ? option.id : option.name"
                    :value="'id' in option ? option.id : ''"
                    :data-self-option="'id' in option ? option.id : ''"
                    class="rounded-md py-1.5 text-xs whitespace-normal break-words sm:text-sm"
                  >
                    {{ option.name }}
                  </DropdownMenuRadioItem>
                </DropdownMenuRadioGroup>
              </div>
              <div
                v-if="(state.keys.data?.nextOffset ?? 0) < (state.keys.data?.total ?? 0) || state.keys.status === 'loading'"
                class="border-t border-gray-100 p-1"
              >
                <Button
                  v-if="(state.keys.data?.nextOffset ?? 0) < (state.keys.data?.total ?? 0)"
                  variant="ghost"
                  size="sm"
                  class="h-8 w-full text-xs text-gray-600 hover:text-gray-900"
                  :disabled="state.keys.status === 'loading'"
                  @click="controller.options('keys', searchDraft, true)"
                >
                  {{ t('selfStatistics.more') }}
                </Button>
                <p
                  v-if="state.keys.status === 'loading'"
                  role="status"
                  class="flex items-center justify-center gap-1.5 py-1.5 text-xs text-gray-500"
                >
                  <Loader2 class="size-3.5 animate-spin" aria-hidden="true" />
                  <span>{{ t('common.loading') }}</span>
                </p>
              </div>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>

        <div class="min-w-0 sm:w-40 md:w-44">
          <Select
            :model-value="visible ? (query.filters.operation ?? 'ALL') : 'ALL'"
            :disabled="!visible"
            @update:model-value="filters({ ...query.filters, operation: $event === 'ALL' ? undefined : ($event as SelfStatisticsOperation) })"
          >
            <SelectTrigger
              class="w-full transition-colors hover:bg-gray-50"
              :class="visible && query.filters.operation ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white'"
              :aria-label="t('selfStatistics.operation')"
              data-self-filter="OPERATION"
            >
              <span class="flex min-w-0 items-center gap-1.5">
                <span class="shrink-0 text-xs text-gray-400">{{ t('selfStatistics.operation') }}</span>
                <SelectValue />
              </span>
            </SelectTrigger>
            <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
              <SelectItem value="ALL" class="rounded-md text-xs sm:text-sm">{{ t('selfStatistics.all') }}</SelectItem>
              <SelectItem
                v-for="operation in RECORD_OPERATIONS"
                :key="operation"
                :value="operation"
                class="rounded-md text-xs sm:text-sm"
              >
                {{ t(`selfStatistics.operations.${operation}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>

        <div
          class="flex min-w-0 items-center justify-end gap-1 sm:ml-auto"
          data-self-statistics-actions
        >
          <Button
            variant="ghost"
            size="sm"
            class="h-9 px-2.5 text-xs text-gray-500 hover:bg-gray-100/80 hover:text-gray-900"
            :disabled="!visible || !hasFilters"
            data-self-reset
            @click="resetFilters"
          >
            {{ t('selfStatistics.reset') }}
          </Button>
          <HelpHint :label="t('selfStatistics.help')" align="end" content-class="w-80 space-y-2">
            <p>{{ t('selfStatistics.evidenceHelp') }}</p>
            <div v-if="resolved" class="border-t border-gray-100 pt-2 font-mono text-[11px] text-gray-500">
              {{ resolved.timezone }} · {{ t('selfStatistics.asOf', { time: timestamp(resolved.as_of_ms) }) }}
            </div>
            <p v-if="data && !data.query_complete" class="rounded-md bg-amber-50 px-2 py-1.5 text-[11px] text-amber-800">
              {{ t('selfStatistics.building') }}
            </p>
          </HelpHint>
        </div>
      </div>

      <SelfErrorNotice
        v-if="state.resolution.status === 'failure' && visible"
        context="query"
        :reason="state.resolution.reason"
        :title="t('selfStatistics.timeFailed')"
        retry-read
        @retry="controller.retry('resolution')"
      />

      <!-- Unified Summary KPIs + Compact Horizontal Breakdown & Performance Strip -->
      <section class="min-w-0 border-b border-gray-100 pb-6" data-self-statistics-summary>
        <div class="flex items-center gap-1.5">
          <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfStatistics.summary') }}</h2>
          <HelpHint :label="t('selfStatistics.comparison')" align="start" content-class="w-80 space-y-2.5">
            <p>{{ t('selfStatistics.comparisonHelp') }}</p>
            <dl v-if="resolved" class="space-y-1.5 border-t border-gray-100 pt-2 text-[11px]">
              <div>
                <dt class="text-gray-400">{{ t('selfStatistics.currentRange') }}</dt>
                <dd class="mt-0.5 font-mono text-gray-700 tabular-nums">
                  {{ timestamp(resolved.current.start_ms) }} – {{ timestamp(Math.max(resolved.current.start_ms, resolved.current.end_ms - 1)) }}
                </dd>
              </div>
              <div>
                <dt class="text-gray-400">{{ t('selfStatistics.previousRange') }}</dt>
                <dd class="mt-0.5 font-mono text-gray-700 tabular-nums">
                  <template v-if="resolved.previous">
                    {{ timestamp(resolved.previous.start_ms) }} – {{ timestamp(resolved.previous.end_ms - 1) }}
                  </template>
                  <span v-else class="font-sans text-gray-400">{{ t('selfStatistics.notComparable') }}</span>
                </dd>
              </div>
              <div class="pt-0.5 font-mono text-gray-400">
                {{ resolved.timezone }}<template v-if="calendarAdjusted"> · {{ t('selfStatistics.calendarAdjusted') }}</template>
              </div>
            </dl>
          </HelpHint>
        </div>

        <SelfErrorNotice
          v-if="visible && state.current.status === 'failure'"
          context="query"
          :reason="state.current.reason"
          :title="t('selfStatistics.loadFailed')"
          retry-read
          class="mt-3"
          @retry="controller.retry('current')"
        />
        <SelfErrorNotice
          v-if="visible && state.previous.status === 'failure'"
          context="query"
          :reason="state.previous.reason"
          :title="t('selfStatistics.previousFailed')"
          retry-read
          class="mt-3"
          @retry="controller.retry('previous')"
        />

        <dl
          class="mt-4 grid min-w-0 grid-cols-2 gap-x-6 gap-y-5 sm:grid-cols-4 sm:gap-x-0 sm:divide-x sm:divide-gray-100"
          data-self-statistics-totals
        >
          <div
            v-for="(item, index) in summary"
            :key="item.key"
            class="min-w-0"
            :class="[index === 0 ? 'sm:pr-6' : index === summary.length - 1 ? 'sm:pl-6' : 'sm:px-6']"
            :data-self-summary="item.key"
          >
            <dt class="text-xs font-medium leading-4 text-gray-500">{{ item.label }}</dt>
            <dd class="mt-1.5 flex min-h-8 items-center break-words text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
              <Skeleton v-if="coreLoading" class="h-7 w-20" />
              <template v-else-if="data && item.token?.value !== null && item.token">
                <TokenAmount :value="item.token.value" />
              </template>
              <span v-else>{{ data || !item.token ? item.value : '/' }}</span>
            </dd>
            <dd
              v-if="data || coreLoading"
              class="mt-1.5 flex min-h-5 items-center text-xs leading-5 tabular-nums"
              :data-self-comparison="item.key"
            >
              <Skeleton v-if="coreLoading || state.previous.status === 'loading' || state.previous.status === 'idle'" class="h-4 w-14 rounded" />
              <span
                v-else-if="hasRealChange(item.change)"
                class="inline-flex items-center rounded bg-gray-100 px-1.5 py-0.5 text-[11px] leading-4 font-medium text-gray-700"
              >
                {{ item.change }}
              </span>
              <span v-else class="text-gray-400">
                {{ item.change ?? t('selfStatistics.notComparable') }}
              </span>
            </dd>
          </div>
        </dl>

        <!-- Zero-Jump Breakdown & Performance Band -->
        <div
          v-if="data || coreLoading"
          class="mt-5 divide-y divide-gray-200/60 rounded-lg border border-gray-100 bg-gray-50/70"
          data-self-statistics-details
        >
          <!-- Request Outcomes -->
          <section class="flex min-w-0 flex-col gap-2 px-4 py-3 sm:flex-row sm:items-center sm:gap-6 sm:px-5">
            <h3 class="w-24 shrink-0 text-xs font-medium text-gray-500">{{ t('selfStatistics.requestDetails') }}</h3>
            <dl class="flex min-h-5 min-w-0 flex-1 flex-wrap items-center gap-x-6 gap-y-2 text-xs">
              <div
                v-for="key in (['success', 'error', 'cancelled'] as const)"
                :key="key"
                class="flex items-center gap-2"
              >
                <dt class="flex items-center gap-1.5 text-gray-500">
                  <span class="size-1.5 shrink-0 rounded-full" :class="requestOutcomeDots[key]" aria-hidden="true" />
                  <span>{{ t(`selfStatistics.requests.${key}`) }}</span>
                </dt>
                <dd class="flex min-h-4 items-center font-semibold text-gray-900 tabular-nums">
                  <template v-if="data">{{ count(data.requests[key]) }}</template>
                  <Skeleton v-else class="h-3.5 w-8" />
                </dd>
              </div>
            </dl>
          </section>

          <!-- Token Breakdown -->
          <section class="flex min-w-0 flex-col gap-2.5 px-4 py-3 sm:flex-row sm:items-start sm:gap-6 sm:px-5">
            <h3 class="w-24 shrink-0 text-xs font-medium text-gray-500 sm:pt-0.5">{{ t('selfStatistics.tokenDetails') }}</h3>
            <dl v-if="data" class="grid min-w-0 flex-1 grid-cols-2 gap-x-5 gap-y-2.5 sm:grid-cols-3 lg:grid-cols-6">
              <div v-for="row in tokenRows" :key="row.key" class="min-w-0">
                <dt class="min-h-4 text-[11px] leading-4 text-gray-500">{{ row.label }}</dt>
                <dd class="mt-0.5 min-h-4 text-xs leading-4 font-semibold text-gray-900 tabular-nums">
                  <template v-if="row.value !== null"><TokenAmount :value="row.value" /></template>
                  <span v-else>{{ t('selfStatistics.unknown') }}</span>
                </dd>
              </div>
              <div v-if="cacheRatio !== null" class="min-w-0">
                <dt class="flex min-h-4 items-center gap-1 text-[11px] leading-4 text-gray-500">
                  <span>{{ t('selfStatistics.cacheRatio') }}</span>
                  <HelpHint
                    :label="t('selfStatistics.cacheRatio')"
                    :content="`${t('selfHome.cacheRatioHelp')}\n${t('statisticsLabels.cacheSamples', { count: integer(data.tokens.cache_ratio.valid_samples) })}`"
                    class="size-4"
                  />
                </dt>
                <dd class="mt-0.5 min-h-4 text-xs leading-4 font-semibold text-gray-900 tabular-nums">{{ cacheRatio }}</dd>
              </div>
            </dl>
            <dl v-else class="grid min-w-0 flex-1 grid-cols-2 gap-x-5 gap-y-2.5 sm:grid-cols-3 lg:grid-cols-6">
              <div v-for="key in tokenKeys" :key="key" class="min-w-0">
                <dt class="min-h-4 text-[11px] leading-4 text-gray-500">{{ t(`selfStatistics.tokens.${key}`) }}</dt>
                <dd class="mt-0.5 flex min-h-4 items-center"><Skeleton class="h-3.5 w-14" /></dd>
              </div>
              <div class="min-w-0">
                <dt class="min-h-4 text-[11px] leading-4 text-gray-500">{{ t('selfStatistics.cacheRatio') }}</dt>
                <dd class="mt-0.5 flex min-h-4 items-center"><Skeleton class="h-3.5 w-12" /></dd>
              </div>
            </dl>
          </section>

          <!-- Performance -->
          <section class="flex min-w-0 flex-col gap-2.5 px-4 py-3 sm:flex-row sm:items-center sm:gap-6 sm:px-5">
            <h3 class="w-24 shrink-0 text-xs font-medium text-gray-500">{{ t('selfStatistics.performance.title') }}</h3>
            <div class="flex min-h-[2.125rem] min-w-0 flex-1 items-center">
              <dl
                v-if="data && performanceRows.length > 0"
                class="grid min-w-0 flex-1 grid-cols-2 gap-x-5 gap-y-2.5 lg:grid-cols-4"
              >
                <div
                  v-for="row in performanceRows"
                  :key="row.key"
                  class="min-w-0"
                  :data-self-performance="row.key"
                >
                  <dt class="flex min-h-4 min-w-0 items-center gap-1 text-[11px] leading-4 text-gray-500">
                    <span class="truncate">{{ row.label }}</span>
                    <HelpHint :label="row.label" :content="row.hint" class="size-4" />
                  </dt>
                  <dd class="mt-0.5 min-h-4 whitespace-nowrap text-xs leading-4 font-semibold text-gray-900 tabular-nums">{{ row.text }}</dd>
                </div>
              </dl>
              <dl
                v-else-if="coreLoading"
                class="grid min-w-0 flex-1 grid-cols-2 gap-x-5 gap-y-2.5 lg:grid-cols-4"
              >
                <div v-for="index in 4" :key="index" class="min-w-0 space-y-1">
                  <Skeleton class="h-3.5 w-20" />
                  <Skeleton class="h-3.5 w-16" />
                </div>
              </dl>
              <p v-else class="text-xs text-gray-400">{{ t('selfStatistics.noPerformanceSamples') }}</p>
            </div>
          </section>
        </div>
      </section>

      <!-- Compact Three-Chart Trend Section -->
      <section class="min-w-0 border-b border-gray-100 pb-6" data-self-statistics-trend>
        <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfStatistics.trend') }}</h2>
        <div class="mt-3.5 grid min-w-0 gap-4 md:grid-cols-2 xl:grid-cols-3">
          <article
            v-for="trend in charts"
            :key="trend.kind"
            class="relative flex min-w-0 flex-col rounded-lg border border-gray-200/80 bg-white p-4"
            :class="trend.kind === 'REQUESTS' && 'md:col-span-2 xl:col-span-1'"
          >
            <div class="flex min-h-4 items-center justify-between gap-2">
              <h3 class="text-xs font-semibold text-gray-900">{{ t(`selfStatistics.trends.${trend.kind}`) }}</h3>
              <span
                v-if="trend.kind === 'WALLET' && data"
                class="font-mono text-[11px] font-medium text-gray-400"
              >
                {{ data.summary.wallet.currency }}
              </span>
            </div>
            <div class="mt-2 h-52 w-full min-w-0" :data-self-statistics-chart="trend.kind">
              <ECharts v-if="data" class="h-full w-full" :option="trend.option" />
              <Skeleton v-else-if="coreLoading" class="size-full rounded-md" />
            </div>
            <div v-if="data" class="sr-only left-0 top-0" :data-self-statistics-trend-data="trend.kind">
              <Table>
                <caption>{{ t(`selfStatistics.trends.${trend.kind}`) }}</caption>
                <TableHeader>
                  <TableRow>
                    <TableHead>{{ t('selfStatistics.bucket') }}</TableHead>
                    <TableHead v-for="metric in trend.metrics" :key="metric">
                      {{ t(`selfStatistics.metrics.${metric}`) }}
                    </TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  <TableRow v-for="point in data.trend" :key="point.start_ms">
                    <TableCell>
                      {{ trendTimestamp(point) }}
                      <template v-if="data.granularity !== 'DAY'"> · {{ analysisUtcOffset(point.utc_offset_seconds) }}</template>
                    </TableCell>
                    <TableCell v-for="metric in trend.metrics" :key="metric">
                      {{ trendValue(point, metric) }}
                    </TableCell>
                  </TableRow>
                </TableBody>
              </Table>
            </div>
          </article>
        </div>
      </section>

      <!-- Model Breakdown -->
      <SelfStatisticsModels
        :block="modelsBlock"
        :grouping="query.grouping"
        :order="query.order"
        :page="query.page"
        :currency="data?.summary.wallet.currency"
        @change="controller.table"
        @retry="controller.retry('models')"
      />
    </div>
  </div>
</template>
