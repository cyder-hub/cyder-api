<script setup lang="ts">
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfHomeStatistics, getSelfOverview } from "@/services/selfHome";
import { beginPageMeasurement } from "@/services/performance";
import { createInitialRead } from "@/services/initialRead";
import { Loader2, RefreshCw } from "lucide-vue-next";
import type { SelfHomeStatistics, SelfHomeTotals, SelfOverview } from "@/services/types/self";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { knownTokenTotal, selfBaseUrls, selfTrendSeries, tokenEvidenceIncomplete, walletText, type SelfTrendMetric } from "./homePresentation";

const { t, locale } = useAppI18n();
const overview = ref<SelfOverview | null>(null);
const statistics = ref<SelfHomeStatistics | null>(null);
const loading = ref(true);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const failed = ref(false);
const metric = ref<SelfTrendMetric>("REQUESTS");
const bases = computed(() => selfBaseUrls(overview.value?.browser_origin ?? null,
  typeof window === "undefined" ? "" : window.location.origin));
let controller: AbortController | null = null;
function pause(): void {controller?.abort();controller=null;loading.value=false;}

async function load(): Promise<void> {
  if (controller || document.visibilityState !== "visible" || accountVerificationState().pending) return;
  const current = new AbortController();
  controller = current;
  loading.value = true;
  failed.value = false; failureReason.value = "UNAVAILABLE";
  const measurement = beginPageMeasurement("SELF_HOME");
  const results = await Promise.allSettled([
    getSelfOverview(current.signal,measurement?.parent_id), getSelfHomeStatistics(current.signal,measurement?.parent_id),
  ]);
  if (current.signal.aborted || controller !== current) { measurement?.finish("CANCELLED"); return; }
  measurement?.ready();
  if (results[0].status === "fulfilled") overview.value = results[0].value;
  if (results[1].status === "fulfilled") statistics.value = results[1].value;
  failed.value = results.some((result) => result.status === "rejected");
  const rejection = results.find((result) => result.status === "rejected");
  failureReason.value = rejection?.status === "rejected" ? selfQueryReason(rejection.reason) : "UNAVAILABLE";
  loading.value = false;
  controller = null;
  measurement?.finish(failed.value ? "FAILURE" : "SUCCESS");
}

const initialRead=createInitialRead(load,()=>document.visibilityState!=="visible"||accountVerificationState().pending);
function visibilityChanged(): void {
  if (document.visibilityState !== "visible") pause();
  else initialRead();
}
const stopScope = onAccountScopeChange(() => {
  pause();
  overview.value = null;
  statistics.value = null;
  failed.value = false; failureReason.value = "UNAVAILABLE";
});
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) pause();
  else initialRead();
});
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged);initialRead(); });
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", visibilityChanged);
  stopScope(); stopVerification(); pause();
});

const integer = (value: number | string) => formatIntegerString(String(value), locale.value) ?? t("selfHome.unknown");
function token(value: string | null, totals: SelfHomeTotals): string {
  if (value === null) return t("selfHome.unknown");
  return `${tokenEvidenceIncomplete(totals) ? "≥" : ""}${integer(value)}`;
}
function money(totals: SelfHomeTotals): string {
  const text = walletText(totals);
  if (!text) return t("selfHome.unknown");
  return `${totals.wallet_debit_state === "KNOWN_LOWER_BOUND" ? "≥" : ""}${text}`;
}
function request(totals: SelfHomeTotals): string { return integer(totals.request_count); }
function trendValue(totals: SelfHomeTotals): string {
  return metric.value === "REQUESTS" ? request(totals)
    : metric.value === "TOKENS" ? token(knownTokenTotal(totals), totals) : money(totals);
}
function summary(value: SelfHomeTotals): Array<{ key: string; label: string; text: string }> {
  return [
    { key: "requests", label: t("selfHome.requests"), text: request(value) },
    { key: "input", label: t("selfHome.inputTokens"), text: token(value.input_tokens_known, value) },
    { key: "output", label: t("selfHome.outputTokens"), text: token(value.output_tokens_known, value) },
    { key: "money", label: t("selfHome.walletDebit"), text: money(value) },
  ];
}
const todayRows = computed(() => statistics.value ? summary(statistics.value.today) : []);
const lifetimeRows = computed(() => statistics.value ? summary(statistics.value.lifetime) : []);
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
      data: selfTrendSeries(page, metric.value), lineStyle: { width: 2 } }],
  };
});

async function copyBase(url: string): Promise<void> {
  const copied = await copyText(url);
  if (copied) toastController.success(t("selfHome.copied"));
  else toastController.error(t("selfHome.copyFailed"));
}
</script>

<template>
  <div class="app-page" data-self-home><div class="app-page-shell space-y-6">
    <div class="flex justify-end"><Button variant="outline" size="sm" :disabled="loading" data-self-refresh @click="load"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
    <div v-if="loading && !overview && !statistics" role="status" class="text-sm text-gray-500">{{ t("common.loading") }}</div>
    <SelfErrorNotice v-if="failed" context="query" :reason="failureReason" :title="t('selfHome.loadFailed')" retry-read @retry="load" />

    <section v-if="overview" class="rounded-lg border border-gray-200 bg-white p-4 sm:p-5" data-self-overview>
      <h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.account") }}</h2>
      <dl class="mt-3 grid gap-x-6 gap-y-3 text-sm sm:grid-cols-2 lg:grid-cols-3">
        <div><dt class="text-xs text-gray-500">{{ t("selfHome.balance") }}</dt><dd class="mt-1 font-semibold tabular-nums text-gray-900">{{ formatPicoAmountString(overview.balance_picos, overview.currency) }}</dd></div>
        <div><dt class="text-xs text-gray-500">{{ t("selfHome.keys") }}</dt><dd class="mt-1 font-medium tabular-nums">{{ integer(overview.key_count) }} / {{ integer(overview.max_keys_per_user) }}</dd></div>
        <div><dt class="text-xs text-gray-500">{{ t("selfHome.resources") }}</dt><dd class="mt-1 font-medium tabular-nums">{{ t("selfHome.providerModelCount", { providers: overview.visible_provider_count, models: overview.visible_model_count }) }}</dd></div>
        <div><dt class="text-xs text-gray-500">{{ t("selfHome.rpm") }}</dt><dd class="mt-1 font-medium">{{ overview.rate_limit_rpm === null ? t("selfHome.unlimited") : integer(overview.rate_limit_rpm) }}</dd></div>
        <div><dt class="text-xs text-gray-500">{{ t("selfHome.concurrency") }}</dt><dd class="mt-1 font-medium">{{ overview.max_concurrent_requests === null ? t("selfHome.unlimited") : integer(overview.max_concurrent_requests) }}</dd></div>
      </dl>
    </section>

    <section v-if="statistics" class="rounded-lg border border-gray-200 bg-white p-4 sm:p-5" data-self-statistics>
      <div class="flex flex-wrap items-start justify-between gap-3"><div><h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.statistics") }}</h2><p class="mt-1 text-xs text-gray-500">{{ statistics.timezone }} · {{ statistics.query_complete ? t("homeStats.factQueryComplete") : "" }}</p></div></div>
      <div class="mt-4 grid gap-5 md:grid-cols-2">
        <div><h3 class="text-sm font-semibold">{{ t("selfHome.today") }}</h3><dl class="mt-2 divide-y divide-gray-100"><div v-for="row in todayRows" :key="row.key" class="flex justify-between gap-3 py-2 text-sm"><dt class="text-gray-500">{{ row.label }}</dt><dd class="break-all text-right font-medium tabular-nums">{{ row.text }}</dd></div></dl></div>
        <div><h3 class="text-sm font-semibold">{{ t("selfHome.lifetime") }}</h3><dl class="mt-2 divide-y divide-gray-100"><div v-for="row in lifetimeRows" :key="row.key" class="flex justify-between gap-3 py-2 text-sm"><dt class="text-gray-500">{{ row.label }}</dt><dd class="break-all text-right font-medium tabular-nums">{{ row.text }}</dd></div></dl></div>
      </div>
      <div class="mt-5 border-t border-gray-100 pt-4"><div class="flex flex-wrap items-center justify-between gap-3"><h3 class="text-sm font-semibold">{{ t("selfHome.trend") }}</h3><Select v-model="metric"><SelectTrigger class="w-44"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="REQUESTS">{{ t("selfHome.metric.REQUESTS") }}</SelectItem><SelectItem value="TOKENS">{{ t("selfHome.metric.TOKENS") }}</SelectItem><SelectItem value="WALLET">{{ t("selfHome.metric.WALLET") }}</SelectItem></SelectContent></Select></div><div class="mt-3 h-48 w-full min-w-0"><ECharts class="h-full w-full" :option="chart" /></div><table class="sr-only"><caption>{{ t("selfHome.trend") }}</caption><thead><tr><th scope="col">{{ t("selfHome.bucket") }}</th><th scope="col">{{ t(`selfHome.metric.${metric}`) }}</th></tr></thead><tbody><tr v-for="point in statistics.trend" :key="point.start_ms"><th scope="row">{{ point.local_start }} · UTC{{ point.utc_offset_seconds >= 0 ? '+' : '' }}{{ point.utc_offset_seconds / 3600 }}</th><td>{{ trendValue(point.totals) }}</td></tr></tbody></table><p class="mt-2 text-xs text-gray-500">{{ t("selfHome.trendHelp") }}</p></div>
    </section>

    <section v-if="overview" class="rounded-lg border border-gray-200 bg-white p-4 sm:p-5" data-self-bases><h2 class="text-base font-semibold text-gray-900">{{ t("selfHome.quickUse") }}</h2><p class="mt-1 text-xs text-gray-500">{{ t("selfHome.responsesNote") }}</p><div class="mt-3 divide-y divide-gray-100"><div v-for="base in bases" :key="base.kind" class="flex flex-col gap-2 py-2 sm:flex-row sm:items-center sm:justify-between"><div class="min-w-0"><p class="text-xs text-gray-500">{{ t(`selfHome.base.${base.kind}`) }}</p><p class="break-all font-mono text-xs text-gray-700">{{ base.url }}</p></div><Button variant="outline" size="sm" class="self-start shrink-0 sm:self-auto" @click="copyBase(base.url)">{{ t("selfHome.copy") }}</Button></div></div></section>
  </div></div>
</template>
