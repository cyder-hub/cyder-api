<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import { Button } from "@/components/ui/button";
import type { StatisticsMoneyMetric, StatisticsPage } from "@/services/types/statistics";
import { RouteName } from "@/router/route-names";
import { formatPicoAmountString, formatTokenCount, formatIntegerString, formatRequestCount, formatAggregatePicoAmount, formatSeconds } from "@/utils/exactAmounts";
import { recordDrilldownQuery } from "@/utils/operationsStatisticsPresentation";
import { selectedMoney, modelRowIdentity, moneyTrendSeries, requestTrendSeries, tokenTrendSeries, ttftTrendSeries, tokenValueState, zeroFilledSeries } from "@/utils/statisticsPresentation";

type Kind = "request" | "token" | "money" | "ttft";
interface Summary { label: string; value: string | null; tokens?: boolean; hint?: string }
interface Line { name: string; values: (number | null)[]; exact: (index: number) => string }
const props = defineProps<{ kind: Kind; page: StatisticsPage; home?: boolean }>();
const emit = defineEmits<{metric:[StatisticsMoneyMetric]}>();
const { t, locale } = useI18n();
const unavailable = () => props.home ? "/" : t("homeStats.noValidData");
const integer = (value: string | number | bigint) => formatRequestCount(value, locale.value) ?? unavailable();
const moneyText = (value: string) => formatAggregatePicoAmount(value, "USD") ?? unavailable();
const average = (sum: string, count: string) => {
  const value = formatSeconds(sum, count);
  return value == null ? unavailable() : `${value} s`;
};
const availableTokens = computed(() => props.page.view === "REQUEST" || props.page.include_usage_details);
const token = (quantity: StatisticsPage["current"]["totals"]["usage"]["input_tokens"]) => {
  const value = tokenValueState(quantity.known_sum, [quantity]);
  return { value: availableTokens.value ? value.known : null, tokens: true,
    hint: value.partial ? t("homeStats.partial") : undefined };
};
const amount = computed(() => selectedMoney(props.page.current.totals, props.page.metric));
const summary = computed<Summary[]>(() => {
  const totals = props.page.current.totals;
  if (props.kind === "token") return [
    ...(props.home ? [] : [{ label: t("usageStatistics.totalTokens"), ...token(totals.usage.known_token_lower_bound) }]),
    { label: t("homeStats.totalInput"), ...token(totals.usage.input_tokens) },
    { label: t("homeStats.output"), ...token(totals.usage.output_tokens) },
    { label: t("homeStats.cacheRead"), ...token(totals.usage.cache_read_input_tokens) },
  ];
  if (props.kind === "request") return [
    { label: t("homeStats.requests"), value: integer(totals.requests.total) },
    { label: t("homeStats.success"), value: integer(totals.requests.success) },
    { label: t("homeStats.failureIncludesCancelled"), value: integer(BigInt(totals.requests.error) + BigInt(totals.requests.cancelled)) },
  ];
  if (props.kind === "money") return [
    { label: t("homeStats.knownUsd"), value: moneyText(amount.value.known_usd_picos) },
  ];
  return [
    { label: t("homeStats.averageTtft"), value: average(totals.quality.ttft.sum_ms, totals.quality.ttft.valid_samples) },
    { label: t("homeStats.validSamples"), value: integer(totals.quality.ttft.valid_samples) },
  ];
});
const sourceAmounts = computed(() => Object.entries(amount.value.source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,value])=>({currency,text:formatAggregatePicoAmount(value,currency)})));
const help = computed(() => {
  if (props.kind === "token" && !availableTokens.value) return t("statisticsV22.usageDetailsHelp");
  if (props.kind === "ttft") return t(props.page.view === "COMPONENT" ? "operationsStatistics.componentQuality" : "operationsStatistics.timingDefinitions.ttft");
  if (props.kind === "money") return [t(`operationsStatistics.moneyDefinitions.${props.page.metric}`), t(amount.value.complete ? "homeStats.complete" : "homeStats.partial")].join(" · ");
  return "";
});
const labels = computed(() => {
  const format = new Intl.DateTimeFormat(locale.value, {
    timeZone: props.page.timezone, ...(props.home ? {} : { month: "2-digit" as const, day: "2-digit" as const }),
    hour: "2-digit", minute: "2-digit", hourCycle: "h23",
  });
  const times = props.page.current.trend.length ? props.page.current.trend.map(point => point.bucket.start_ms)
    : [props.page.current.range.start_ms, props.page.current.range.end_ms];
  return times.map(at => format.format(new Date(at)));
});
const lines = computed<Line[]>(() => {
  const trend = props.page.current.trend;
  if (props.kind === "request") {
    const values = requestTrendSeries(trend);
    return [
      { name: t("homeStats.requests"), values: values.total, exact: index => integer(trend[index]?.totals.requests.total ?? "0") },
      { name: t("homeStats.success"), values: values.success, exact: index => integer(trend[index]?.totals.requests.success ?? "0") },
      { name: t("homeStats.failureIncludesCancelled"), values: values.failure, exact: index => integer(BigInt(trend[index]?.totals.requests.error ?? "0") + BigInt(trend[index]?.totals.requests.cancelled ?? "0")) },
    ];
  }
  if (props.kind === "token") {
    const values = tokenTrendSeries(trend);
    return ([["input_tokens", "totalInput", values.input], ["cache_read_input_tokens", "cacheRead", values.cacheRead], ["output_tokens", "output", values.output]] as const).map(([key, label, points]) => ({
      name: t(`homeStats.${label}`), values: availableTokens.value ? points : points.map(() => 0),
      exact: index => {
        const quantity = trend[index]?.totals.usage[key];
        const state = quantity && token(quantity);
        return state?.value != null ? `${formatTokenCount(state.value, locale.value)}${BigInt(state.value) >= 1_000_000n ? ` (${formatIntegerString(state.value, locale.value)})` : ""}${state.hint ? ` · ${state.hint}` : ""}` : "0";
      },
    }));
  }
  if (props.kind === "money") return [{
    name: t("homeStats.knownUsd"), values: moneyTrendSeries(trend, props.page.metric), exact: index => {
      const value = trend[index] && selectedMoney(trend[index].totals, props.page.metric);
      return value ? `${moneyText(value.known_usd_picos)}${value.complete ? "" : ` · ${t("homeStats.partial")}`}` : "USD 0.000";
    },
  }];
  return [{ name: t("homeStats.averageTtft"), values: props.page.view === "COMPONENT" ? trend.map(() => 0) : ttftTrendSeries(trend),
    exact: index => { const value = trend[index]?.totals.quality.ttft; return value && props.page.view === "REQUEST" ? average(value.sum_ms, value.valid_samples) : "0 s"; } }];
});
const chartOption = computed<EChartsOption>(() => ({
  animationDuration: 180, color: ["#111827", "#6b7280", "#9ca3af", "#d1d5db"],
  tooltip: { trigger: "axis", renderMode: "richText", appendToBody: true, formatter: (params: unknown) => {
    const items = (Array.isArray(params) ? params : [params]) as { dataIndex?: number }[];
    const index = items[0]?.dataIndex ?? -1;
    return index < 0 ? "" : [labels.value[index], ...lines.value.map(line => `${line.name}: ${line.exact(index)}`)].join("\n");
  } },
  legend: { show: lines.value.length > 1, type: "scroll", top: 0, icon: "roundRect", textStyle: { color: "#6b7280", fontSize: 11 } },
  grid: { left: 8, right: 12, top: lines.value.length > 1 ? 40 : 14, bottom: 24, containLabel: true },
  xAxis: { type: "category", boundaryGap: false, data: labels.value, axisLabel: { color: "#6b7280", hideOverlap: true }, axisLine: { lineStyle: { color: "#e5e7eb" } }, axisTick: { show: false } },
  yAxis: { type: "value", min: 0, axisLabel: { color: "#6b7280", formatter: (value: number) => props.kind === "token" ? formatTokenCount(BigInt(Math.round(value)), locale.value) ?? "0" : props.kind === "request" ? formatRequestCount(BigInt(Math.round(value)), locale.value) ?? "0" : props.kind === "ttft" ? String(Number(value.toFixed(3))) : value.toFixed(3) }, splitLine: { lineStyle: { color: "#e5e7eb", type: "dashed" } } },
  series: lines.value.map(line => ({ name: line.name, type: "line" as const, showSymbol: false, connectNulls: false, data: zeroFilledSeries(line.values), lineStyle: { width: 2 } })),
}));
const ranks = computed(() => props.page.models.items.map(row => {
  const identity = { id: modelRowIdentity(row), label: row.name ?? (row.group.id ? `#${row.group.id}` : t(`usageStatistics.groupKinds.${row.group.kind}`)), query: Object.fromEntries(recordDrilldownQuery(props.page, row.group)) };
  if (props.kind === "request") return { ...identity, value: row.current.requests.total, display: integer(row.current.requests.total), tokens: false, hint: undefined };
  if (props.kind === "token") { const state = token(row.current.usage.known_token_lower_bound); return { ...identity, ...state, value: state.value ?? "0", display: state.value, tokens: true }; }
  if (props.kind === "money") { const value = selectedMoney(row.current, props.page.metric); return { ...identity, value: value.known_usd_picos, display: formatPicoAmountString(value.known_usd_picos, "USD") ?? unavailable(), tokens: false, hint: value.complete ? undefined : t("homeStats.partial") }; }
  const value = row.current.quality.ttft;
  return { ...identity, value: props.page.view === "REQUEST" && BigInt(value.valid_samples) > 0n ? String(BigInt(value.sum_ms) * 1000n / BigInt(value.valid_samples)) : "0", display: `${props.page.view === "REQUEST" ? average(value.sum_ms, value.valid_samples) : unavailable()} · n=${integer(value.valid_samples)}`, tokens: false, hint: undefined };
}));
const rankMax = computed(() => ranks.value.reduce((max, row) => BigInt(row.value) > max ? BigInt(row.value) : max, 0n));
const width = (value: string) => rankMax.value > 0n ? `${Number(BigInt(value) * 1000n / rankMax.value) / 10}%` : "0%";
</script>

<template>
  <section class="@container flex min-w-0 flex-col gap-4 border-t border-border pt-5" :data-home-group="home ? kind : undefined" :data-usage-group="home ? undefined : kind">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <div class="flex items-center gap-1.5"><h2 class="text-base font-semibold">{{ t(`homeStats.groups.${kind}`) }}</h2><HelpHint v-if="help" :label="t(`homeStats.groups.${kind}`)" :content="help" class="size-5" /></div>
        <div class="mt-2 flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted-foreground">
          <span v-for="(item, index) in summary" :key="index">{{ item.label }} <strong class="font-medium text-foreground tabular-nums"><TokenAmount v-if="item.tokens" :value="item.value" :hint="item.hint" /><span v-else>{{ item.value }}</span></strong></span>
        </div>
        <div v-if="kind === 'money' && sourceAmounts.length" class="mt-2 flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums"><span v-for="item in sourceAmounts" :key="item.currency">{{ item.text }}</span></div>
      </div>
      <div v-if="home && kind === 'money'" class="flex shrink-0 gap-1" :aria-label="t('homeStats.moneyMetric')">
        <Button size="sm" :variant="page.metric === 'VALUATION' ? 'default' : 'outline'" @click="emit('metric', 'VALUATION')">{{ t('homeStats.valuation') }}</Button>
        <Button size="sm" :variant="page.metric === 'COST' ? 'default' : 'outline'" @click="emit('metric', 'COST')">{{ t('homeStats.cost') }}</Button>
      </div>
    </div>
    <div class="grid min-w-0 gap-4 @min-[32rem]:grid-cols-[minmax(0,1.65fr)_minmax(0,1fr)]">
      <div class="min-w-0 rounded-lg border border-border bg-background p-3" data-statistics-trend>
        <h3 class="text-xs font-medium text-muted-foreground">{{ t(home ? 'homeStats.todayTrend' : 'usageStatistics.trend') }}</h3>
        <div class="mt-2" :class="home ? 'h-60 min-h-60' : 'h-64 min-h-64'"><ECharts class="size-full" :option="chartOption" /></div>
      </div>
      <div class="min-w-0 rounded-lg border border-border bg-background p-3" data-statistics-ranks>
        <h3 class="text-xs font-medium text-muted-foreground">{{ t('usageStatistics.modelsOrdered', {order:t(`usageStatistics.orders.${page.models.order}`)}) }}</h3>
        <ol v-if="ranks.length" class="mt-3 flex max-h-60 flex-col gap-3 overflow-y-auto">
          <li v-for="(row, index) in ranks" :key="row.id" class="min-w-0">
            <div class="flex min-w-0 flex-wrap justify-between gap-x-2 gap-y-1 text-xs">
              <RouterLink :to="{ name: RouteName.Record, query: row.query }" class="min-w-0 break-words underline-offset-4 hover:underline focus-visible:underline">{{ page.models.offset + index + 1 }}. {{ row.label }}</RouterLink>
              <span class="min-w-0 font-medium tabular-nums"><TokenAmount v-if="row.tokens" :value="row.display" :hint="row.hint" /><span v-else>{{ row.display }}</span><HelpHint v-if="row.hint && !row.tokens" :label="row.label" :content="row.hint" class="ml-1 size-4" /></span>
            </div>
            <div class="mt-1 h-1.5 overflow-hidden rounded-full bg-muted"><div class="h-full rounded-full bg-gray-700" :style="{ width: width(row.value) }" /></div>
          </li>
        </ol>
        <p v-else class="mt-5 text-xs text-muted-foreground">{{ home ? '/' : t('homeStats.noValidData') }}</p>
      </div>
    </div>
  </section>
</template>
