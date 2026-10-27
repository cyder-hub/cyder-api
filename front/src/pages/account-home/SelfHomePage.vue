<script setup lang="ts">
import { RouterLink } from "vue-router";
import { RouteName } from "@/router/route-names";
import { Copy, History } from "lucide-vue-next";
import { Skeleton } from "@/components/ui/skeleton";
import SelfBalanceChanges from "./SelfBalanceChanges.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import HelpHint from "@/components/HelpHint.vue";
import { zeroFilledSeries } from "@/utils/statisticsPresentation";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfHomeStatistics, getSelfOverview } from "@/services/selfHome";
import { beginPageMeasurement } from "@/services/performance";
import { createInitialRead } from "@/services/initialRead";
import type { SelfHomeStatistics, SelfHomeTotals, SelfOverview } from "@/services/types/self";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { formatRatioPercent, formatIntegerString, formatPicoAmountString, formatAggregatePicoAmount, formatRequestCount, formatTps, formatTokenCount } from "@/utils/exactAmounts";
import { knownTokenTotal, selfBaseUrls, selfTrendSeries, tokenEvidenceIncomplete, walletText, homeUsageChange, type HomeUsageKey, type SelfTrendMetric } from "./homePresentation";

const { t, locale } = useAppI18n();
const overview = ref<SelfOverview | null>(null);
const statistics = ref<SelfHomeStatistics | null>(null);
const overviewLoading = ref(true);
const statisticsLoading = ref(true);
const overviewFailed = ref(false);
const statisticsFailed = ref(false);
const overviewReason = ref<SelfQueryReason>("UNAVAILABLE");
const statisticsReason = ref<SelfQueryReason>("UNAVAILABLE");
const changesOpen = ref(false);
const metric = ref<SelfTrendMetric>("REQUESTS");
const bases = computed(() => selfBaseUrls(overview.value?.browser_origin ?? null,
  typeof window === "undefined" ? "" : window.location.origin));
let overviewRequest: AbortController | null = null;
let statisticsRequest: AbortController | null = null;
function pause(): void { overviewRequest?.abort(); statisticsRequest?.abort(); overviewRequest = null; statisticsRequest = null; overviewLoading.value = false; statisticsLoading.value = false; }
type ReadOutcome = "SUCCESS" | "FAILURE" | "CANCELLED";
const readBlocked = () => document.visibilityState !== "visible" || accountVerificationState().pending || accountVerificationState().failed;
async function loadOverview(parent?: string): Promise<ReadOutcome> {
  if (overviewRequest || readBlocked()) return "CANCELLED";
  const current = new AbortController(), generation = currentAccountGeneration();
  overviewRequest = current; overviewLoading.value = true; overviewFailed.value = false;
  const valid = () => !current.signal.aborted && overviewRequest === current && generation === currentAccountGeneration();
  try {
    const value = await getSelfOverview(current.signal, parent);
    if (!valid()) return "CANCELLED";
    overview.value = value; return "SUCCESS";
  } catch (error) {
    if (!valid()) return "CANCELLED";
    overviewFailed.value = true; overviewReason.value = selfQueryReason(error); return "FAILURE";
  } finally { if (overviewRequest === current) { overviewRequest = null; overviewLoading.value = false; } }
}
async function loadStatistics(parent?: string): Promise<ReadOutcome> {
  if (statisticsRequest || readBlocked()) return "CANCELLED";
  const current = new AbortController(), generation = currentAccountGeneration();
  statisticsRequest = current; statisticsLoading.value = true; statisticsFailed.value = false;
  const valid = () => !current.signal.aborted && statisticsRequest === current && generation === currentAccountGeneration();
  try {
    const value = await getSelfHomeStatistics(current.signal, parent);
    if (!valid()) return "CANCELLED";
    statistics.value = value; return "SUCCESS";
  } catch (error) {
    if (!valid()) return "CANCELLED";
    statisticsFailed.value = true; statisticsReason.value = selfQueryReason(error); return "FAILURE";
  } finally { if (statisticsRequest === current) { statisticsRequest = null; statisticsLoading.value = false; } }
}
async function load(): Promise<void> {
  if (overviewRequest || statisticsRequest || readBlocked()) return;
  const measurement = beginPageMeasurement("SELF_HOME");
  const outcomes = await Promise.all([loadOverview(measurement?.parent_id), loadStatistics(measurement?.parent_id)]);
  if (!outcomes.includes("CANCELLED")) measurement?.ready();
  measurement?.finish(outcomes.includes("FAILURE") ? "FAILURE" : outcomes.includes("CANCELLED") ? "CANCELLED" : "SUCCESS");
}

const initialRead=createInitialRead(load,readBlocked);
function resumeIncomplete(): void {
  initialRead();
  if (!overview.value && !overviewFailed.value) void loadOverview();
  if (!statistics.value && !statisticsFailed.value) void loadStatistics();
}
function visibilityChanged(): void {
  if (document.visibilityState !== "visible") pause();
  else resumeIncomplete();
}
const stopScope = onAccountScopeChange(() => {
  pause();
  overview.value = null;
  statistics.value = null;
  overviewFailed.value = false; statisticsFailed.value = false; changesOpen.value = false;
});
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending || state.failed) pause();
  else resumeIncomplete();
});
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged);initialRead(); });
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", visibilityChanged);
  stopScope(); stopVerification(); pause();
});

const integer = (value: number | string) => formatIntegerString(String(value), locale.value) ?? t("selfHome.unknown");
function token(value: string | null, totals: SelfHomeTotals): string {
  if (value === null) return t("selfHome.unknown");
  return `${tokenEvidenceIncomplete(totals) ? "≥" : ""}${formatTokenCount(value, locale.value) ?? "/"}`;
}
function money(totals: SelfHomeTotals): string {
  const text = walletText(totals);
  if (!text) return t("selfHome.unknown");
  return `${totals.wallet_debit_state === "KNOWN_LOWER_BOUND" ? "≥" : ""}${text}`;
}
function request(totals: SelfHomeTotals): string { return formatRequestCount(totals.request_count, locale.value) ?? "/"; }
function trendValue(totals: SelfHomeTotals): string {
  return metric.value === "REQUESTS" ? request(totals)
    : metric.value === "TOKENS" ? token(knownTokenTotal(totals), totals) : money(totals);
}
type UsageCell = { key: HomeUsageKey; label: string; text: string; tokenValue?: string | null; partial?: boolean };
function summary(value: SelfHomeTotals): UsageCell[] {
  return [
    { key: "requests", label: t("selfHome.requests"), text: request(value) },
    { key: "input", label: t("selfHome.inputTokens"), text: token(value.input_tokens_known, value), tokenValue: value.input_tokens_known, partial: tokenEvidenceIncomplete(value) },
    { key: "output", label: t("selfHome.outputTokens"), text: token(value.output_tokens_known, value), tokenValue: value.output_tokens_known, partial: tokenEvidenceIncomplete(value) },
    { key: "money", label: t("selfHome.walletDebit"), text: money(value) },
  ];
}
const usageRows = computed<Array<{ key: HomeUsageKey; label: string; values: UsageCell[]; change: string | null }>>(() => {
  if (!statistics.value) return ([['requests','selfHome.requests'],['input','selfHome.inputTokens'],['output','selfHome.outputTokens'],['money','selfHome.walletDebit']] as const).map(([key, labelKey]) => ({key,label:t(labelKey),values:[{key,label:t(labelKey),text:''},{key,label:t(labelKey),text:''}],change:null}));
  const today = summary(statistics.value.today);
  const lifetime = summary(statistics.value.lifetime);
  return today.map((row, index) => ({ key: row.key, label: row.label, values: [row, lifetime[index]!], change: homeUsageChange(statistics.value!.today, statistics.value!.previous, row.key) }));
});
const dailyMetrics = computed(() => {
  const page = statistics.value;
  if (!page) return (['success','errors','cancelled','ttft','duration','speed'] as const).map(key => ({key,label:t(key === 'success' ? 'selfHome.features.successRate' : key === 'speed' ? 'selfHome.features.outputRate' : `selfHome.features.${key}`),value:'',hint:undefined}));
  const p = page.performance;
  return [
    { key: "success", label: t("selfHome.features.successRate"), value: formatRatioPercent(String(page.today.success_count), String(page.today.request_count), 2) ?? "/", hint: t("selfHome.features.successHelp") },
    { key: "errors", label: t("selfHome.features.errors"), value: integer(page.today.error_count) },
    { key: "cancelled", label: t("selfHome.features.cancelled"), value: integer(page.today.cancelled_count) },
    { key: "ttft", label: t("selfHome.features.ttft"), value: p.average_ttft_ms === null ? "/" : `${Number((Number(p.average_ttft_ms) / 1000).toFixed(3))} s`, hint: t("selfHome.features.ttftHelp", { count: integer(p.ttft_samples) }) },
    { key: "duration", label: t("selfHome.features.duration"), value: p.average_duration_ms === null ? "/" : `${Number((Number(p.average_duration_ms) / 1000).toFixed(3))} s`, hint: t("selfHome.features.durationHelp", { count: integer(p.duration_samples) }) },
    { key: "speed", label: t("selfHome.features.outputRate"), value: p.output_tokens_per_second === null ? "/" : `${formatTps(p.output_tokens_per_second)} tok/s`, hint: t("selfHome.features.rateHelp", { count: integer(p.output_rate_samples) }) },
  ];
});
function homeTime(value: number, timezone = statistics.value?.timezone): string {
  try {
    return new Intl.DateTimeFormat(locale.value, { timeZone: timezone, dateStyle: "short", timeStyle: "short" }).format(new Date(value));
  } catch {
    return "/";
  }
}
const comparisonHelp = computed(() => {
  const page = statistics.value;
  if (!page) return "";
  const range = page.previous_range;
  return [t("selfHome.features.comparisonHelp"), range ? `${page.timezone} · ${homeTime(range.start_ms)} – ${homeTime(range.end_ms)}` : t("selfHome.features.comparisonUnavailable"),
    ...(page.comparison_adjusted ? [t("selfHome.features.calendarAdjusted")] : [])].join("\n");
});
const chart = computed<EChartsOption>(() => {
  const page = statistics.value;
  if (!page) return {};
  return {
    animationDuration: 180,
    color: ["#374151"],
    tooltip: {
      trigger: "axis", renderMode: "richText", appendToBody: true,
      formatter: (params: unknown) => {
        const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
        const point = page.trend[items[0]?.dataIndex ?? -1];
        if (!point) return "";
        const exact = trendValue(point.totals);
        return `${point.local_start} · UTC${point.utc_offset_seconds >= 0 ? "+" : ""}${point.utc_offset_seconds / 3600}\n${t(`selfHome.metric.${metric.value}`)}: ${exact}`;
      },
    },
    grid: { left: 8, right: 12, top: 14, bottom: 24, containLabel: true },
    xAxis: { type: "category", boundaryGap: false,
      data: page.trend.map((point) => new Intl.DateTimeFormat(locale.value, {
        timeZone: page.timezone, hour: "2-digit", minute: "2-digit", hourCycle: "h23",
      }).format(new Date(point.start_ms))),
      axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
    yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280" }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
    series: [{ type: "line", showSymbol: false, connectNulls: false,
      data: zeroFilledSeries(selfTrendSeries(page, metric.value)), lineStyle: { width: 2 } }],
  };
});

const planText = computed(() => {
  const plan = overview.value?.credit_plan;
  if (!plan?.enabled) return t('selfHome.plan.none');
  return t(plan.mode === 'FIXED_GRANT' ? 'selfHome.plan.fixed' : 'selfHome.plan.target', { interval:t(`selfCredit.intervals.${plan.interval}`),amount:formatPicoAmountString(plan.amount_picos) ?? '/',currency:t(overview.value?.currency === 'CNY' ? 'selfHome.plan.cny' : 'selfHome.plan.usd') });
});
function nextPlanTime(value: number): string { return new Intl.DateTimeFormat(locale.value, {dateStyle:'short',timeStyle:'short'}).format(new Date(value)); }

async function copyBase(url: string): Promise<void> {
  const copied = await copyText(url);
  if (copied) toastController.success(t("selfHome.copied"));
  else toastController.error(t("selfHome.copyFailed"));
}
</script>

<template>
  <div class="app-page" data-self-home><div class="app-page-shell">

    <div class="grid min-w-0 gap-6 border-b border-gray-100 pb-6 lg:grid-cols-[minmax(0,1fr)_20rem] lg:gap-8" data-self-home-top>
      <section class="min-w-0" data-self-overview>
        <h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.account") }}</h2>
        <SelfErrorNotice v-if="overviewFailed" context="query" :reason="overviewReason" :title="t('selfHome.loadFailed')" retry-read @retry="loadOverview()" />
        <dl v-if="overview" class="mt-3 grid grid-cols-2 gap-x-6 gap-y-3 text-sm xl:grid-cols-3 [&_dt]:min-h-5">
          <div><dt class="text-xs text-gray-500">{{ t("selfHome.balance") }}</dt><dd class="mt-1 font-semibold tabular-nums text-gray-900">{{ formatAggregatePicoAmount(overview.balance_picos, overview.currency) }}</dd></div>
          <div>
            <dt class="flex items-center gap-1 text-xs text-gray-500">{{ t("selfHome.features.activeKeys") }}<HelpHint :label="t('selfHome.keys')" :content="t('selfHome.features.keyCapacity', { count: overview.key_status.total, max: overview.max_keys_per_user })" class="size-5" /></dt>
            <dd class="mt-1 font-medium tabular-nums"><RouterLink :to="{ name: RouteName.SelfKeys }" class="hover:underline">{{ integer(overview.key_status.active) }} / {{ integer(overview.key_status.total) }}</RouterLink></dd>
            <dd v-if="overview.key_status.expiring > 0" class="mt-1 text-xs text-gray-500"><RouterLink :to="{ name: RouteName.SelfKeys }" class="hover:underline">{{ t('selfHome.features.expiringKeys', { count: overview.key_status.expiring }) }}</RouterLink><HelpHint v-if="overview.key_status.next_expires_at !== null" :label="t('selfHome.features.nextExpiry')" :content="homeTime(overview.key_status.next_expires_at)" class="ml-1 size-5" /></dd>
          </div>
          <div><dt class="text-xs text-gray-500">{{ t("selfHome.resources") }}</dt><dd class="mt-1 font-medium tabular-nums">{{ t("selfHome.providerModelCount", { providers: overview.visible_provider_count, models: overview.visible_model_count }) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t("selfHome.rpm") }}</dt><dd class="mt-1 font-medium">{{ overview.rate_limit_rpm === null ? t("selfHome.unlimited") : integer(overview.rate_limit_rpm) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t("selfHome.concurrency") }}</dt><dd class="mt-1 font-medium">{{ overview.max_concurrent_requests === null ? t("selfHome.unlimited") : integer(overview.max_concurrent_requests) }}</dd></div>
          <div class="col-span-2 sm:col-span-1">
            <dt class="text-xs text-gray-500">{{ t("selfHome.features.creditPlan") }}</dt>
            <dd class="mt-1 flex items-center gap-1 text-xs leading-5" data-self-plan>
              <span class="font-medium">{{ planText }}</span>
              <HelpHint v-if="overview.credit_plan?.enabled && (overview.credit_plan.next_scheduled_at !== null || overview.credit_plan.cap_amount_picos !== null)" :label="t('selfHome.features.creditPlan')" class="size-5"><dl class="text-xs"><div v-if="overview.credit_plan.next_scheduled_at !== null" class="flex justify-between gap-3"><dt>{{ t('selfCredit.nextSchedule') }}</dt><dd>{{ nextPlanTime(overview.credit_plan.next_scheduled_at) }}</dd></div><div v-if="overview.credit_plan.cap_amount_picos !== null" class="mt-1 flex justify-between gap-3"><dt>{{ t('selfCredit.cap') }}</dt><dd>{{ formatPicoAmountString(overview.credit_plan.cap_amount_picos, overview.currency) }}</dd></div></dl></HelpHint>
              <Button variant="ghost" size="icon" class="size-6 shrink-0 text-muted-foreground" :aria-label="t('selfHome.plan.changes')" data-self-plan-history @click="changesOpen = true"><History class="size-3.5" /></Button>
            </dd>
          </div>
        </dl>
        <dl v-else class="mt-3 grid grid-cols-2 gap-x-6 gap-y-3 text-sm xl:grid-cols-3" data-self-overview-loading>
          <div v-for="label in ['selfHome.balance','selfHome.features.activeKeys','selfHome.resources','selfHome.rpm','selfHome.concurrency','selfHome.features.creditPlan'] as const" :key="label"><dt class="text-xs text-muted-foreground">{{ t(label) }}</dt><dd class="mt-2"><Skeleton v-if="overviewLoading" class="h-4 w-20" /><span v-else>/</span></dd></div>
        </dl>
      </section>
      <section class="min-w-0" data-self-bases>
        <div class="flex items-center gap-1">
          <h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.quickUse") }}</h2>
          <HelpHint :label="t('selfHome.quickUse')" :content="t('selfHome.responsesNote')" />
        </div>
        <ul class="mt-2 grid gap-x-6 gap-y-1 sm:grid-cols-2 lg:grid-cols-1">
          <li v-for="base in bases" :key="base.kind" class="flex min-w-0 items-center justify-between gap-3">
            <span class="min-w-0 text-sm text-gray-600">{{ t(`selfHome.base.${base.kind}`) }}</span>
            <Tooltip>
              <TooltipTrigger as-child>
                <Button variant="ghost" size="icon-sm" :disabled="!overview" :aria-label="`${t('selfHome.copy')} · ${t(`selfHome.base.${base.kind}`)}`" :data-copy-base="base.kind" @click="copyBase(base.url)">
                  <Copy class="size-4" aria-hidden="true" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{{ t("selfHome.copy") }} · {{ t(`selfHome.base.${base.kind}`) }}</TooltipContent>
            </Tooltip>
          </li>
        </ul>
      </section>
    </div>

    <section class="min-w-0" data-self-statistics>
      <SelfErrorNotice v-if="statisticsFailed" context="query" :reason="statisticsReason" :title="t('selfHome.loadFailed')" retry-read @retry="loadStatistics()" />
      <div class="flex items-center gap-1">
        <h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.statistics") }}</h2>
        <HelpHint v-if="statistics" :label="t('selfHome.statistics')" :content="statistics.timezone" />
      </div>
      <dl class="mt-3 grid grid-cols-2 gap-x-5 gap-y-3 border-b border-gray-100 pb-4 sm:grid-cols-3 xl:grid-cols-6 [&_dt]:min-h-5" data-self-daily-metrics>
        <div v-for="item in dailyMetrics" :key="item.key" class="min-w-0" :data-self-daily-metric="item.key">
          <dt class="flex items-center gap-1 text-xs text-gray-500">{{ item.label }}<HelpHint v-if="item.hint" :label="item.label" :content="item.hint" class="size-5" /></dt>
          <dd class="mt-1 break-words text-sm font-semibold tabular-nums"><Skeleton v-if="statisticsLoading && !statistics" class="h-4 w-16" /><span v-else>{{ item.value || '/' }}</span></dd>
        </div>
      </dl>
      <div class="mt-3 grid min-w-0 items-start gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)] xl:grid-cols-[minmax(0,28rem)_minmax(0,1fr)]">
        <Table class="w-full table-fixed" container-class="max-w-md lg:max-w-none" data-self-usage-summary>
          <caption class="sr-only">{{ t("selfHome.statistics") }}</caption>
          <TableHeader>
            <TableRow>
              <TableHead class="w-[38%]"><span class="sr-only">{{ t("selfHome.statistics") }}</span></TableHead>
              <TableHead class="text-right text-xs text-gray-500"><span class="inline-flex items-center gap-1">{{ t("selfHome.today") }}<HelpHint v-if="statistics" :label="t('selfHome.features.comparison')" :content="comparisonHelp" class="size-5" /></span></TableHead>
              <TableHead class="text-right text-xs text-gray-500">{{ t("selfHome.lifetime") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow v-for="row in usageRows" :key="row.key" data-self-usage-row>
              <TableHead scope="row" class="h-auto whitespace-normal py-2 text-xs font-normal text-gray-500">{{ row.label }}</TableHead>
              <TableCell v-for="(value, index) in row.values" :key="index" class="whitespace-normal break-words text-right text-xs font-medium tabular-nums">
                <Skeleton v-if="statisticsLoading && !statistics" class="ml-auto h-4 w-16" /><span v-else-if="!statistics">/</span><TokenAmount v-else-if="row.key === 'input' || row.key === 'output'" :value="value.tokenValue" :partial="value.partial" />
                <span v-else>{{ value.text }}</span>
                <span v-if="statistics && index === 0" class="mt-1 block text-[10px] font-normal text-gray-500" :data-self-change="row.key">{{ row.change === 'NEW' ? t('selfHome.features.newActivity') : row.change ?? '/' }}</span>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
        <div class="relative min-w-0" data-self-trend>
          <div class="flex flex-wrap items-center justify-between gap-3">
            <h3 class="text-sm font-semibold">{{ t("selfHome.trend") }}</h3>
            <Select v-model="metric"><SelectTrigger class="w-36"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="REQUESTS">{{ t("selfHome.metric.REQUESTS") }}</SelectItem><SelectItem value="TOKENS">{{ t("selfHome.metric.TOKENS") }}</SelectItem><SelectItem value="WALLET">{{ t("selfHome.metric.WALLET") }}</SelectItem></SelectContent></Select>
          </div>
          <div class="mt-2 h-48 w-full min-w-0"><Skeleton v-if="statisticsLoading && !statistics" class="size-full" /><ECharts v-else-if="statistics" class="h-full w-full" :option="chart" /></div>
          <div v-if="statistics" class="sr-only left-0 top-0" data-self-trend-data>
            <Table>
              <caption>{{ t("selfHome.trend") }}</caption>
              <TableHeader><TableRow><TableHead scope="col">{{ t("selfHome.bucket") }}</TableHead><TableHead scope="col">{{ t(`selfHome.metric.${metric}`) }}</TableHead></TableRow></TableHeader>
              <TableBody><TableRow v-for="point in statistics.trend" :key="point.start_ms"><TableHead scope="row">{{ point.local_start }} · UTC{{ point.utc_offset_seconds >= 0 ? '+' : '' }}{{ point.utc_offset_seconds / 3600 }}</TableHead><TableCell>{{ trendValue(point.totals) }}</TableCell></TableRow></TableBody>
            </Table>
          </div>
        </div>
      </div>
    </section>

    <SelfBalanceChanges v-model:open="changesOpen" :currency="overview?.currency" />
  </div></div>
</template>
