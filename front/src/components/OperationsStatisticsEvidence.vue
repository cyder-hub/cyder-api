<script setup lang="ts">
import { Tabs, TabsList, TabsTrigger, TabsContent } from "@/components/ui/tabs";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { Collapsible, CollapsibleTrigger, CollapsibleContent } from "@/components/ui/collapsible";
import CostAnalysisMaintenance from "@/components/CostAnalysisMaintenance.vue";
import type { OperationsStatisticsPage } from "@/services/types/operationsStatistics";
import { formatIntegerString, formatPicoAmountString, formatRatioPercent } from "@/utils/exactAmounts";
import { selectedMoney } from "@/utils/statisticsPresentation";
import { comparisonText, exactRatio, quantileRange, recordDrilldownQuery } from "@/utils/operationsStatisticsPresentation";

const props=defineProps<{page:OperationsStatisticsPage}>();
const {t,locale}=useI18n();
const maintenanceOpen=ref(false);
const integer=(value:number|string)=>formatIntegerString(String(value),locale.value) ?? t('homeStats.noValidData');
const unavailable=()=>t('homeStats.noValidData');
function range(start:number,end:number) {
  const format=new Intl.DateTimeFormat(locale.value,{timeZone:props.page.timezone,dateStyle:'medium',timeStyle:'medium'});
  return `${format.format(new Date(start))} – ${format.format(new Date(end))}`;
}
const changes=computed(()=>[
  {key:'requests',label:t('homeStats.requests'),value:comparisonText(props.page.comparison.requests,'count',locale.value)},
  {key:'output_tokens',label:t('homeStats.output'),value:comparisonText(props.page.comparison.output_tokens,'count',locale.value)},
  {key:'known_usd_picos',label:t('homeStats.knownUsd'),value:comparisonText(props.page.comparison.known_usd_picos,'money',locale.value)},
]);
const timings=computed(()=>(['total_duration','first_response','ttft'] as const).map(key=>{
  const metric=props.page.current.totals.quality[key];
  const mean=metric.mean_ms?exactRatio(metric.mean_ms.numerator,metric.mean_ms.denominator,2,locale.value):null;
  return {key,metric,mean:mean?`${mean} ms`:unavailable(),p95:quantileRange(metric.p95,locale.value),p99:quantileRange(metric.p99,locale.value)};
}));
const outputRate=computed(()=>{
  const rate=props.page.current.totals.quality.output_rate.tokens_per_second;
  return rate?exactRatio(rate.numerator,rate.denominator,2,locale.value):null;
});
const cache=computed(()=>{
  const tokens=props.page.current.totals.tokens;
  return formatRatioPercent(tokens.cache_ratio.read_tokens,tokens.cache_ratio.total_input_tokens,2);
});
const money=computed(()=>selectedMoney(props.page.current.totals,props.page.metric));
const currencies=computed(()=>Object.entries(money.value.source_picos).sort(([a],[b])=>a.localeCompare(b)).map(([currency,value])=>({currency,value:formatPicoAmountString(value,currency)??unavailable()})));
const gapKeys=['unpriced','unknown_usage','missing_fx','pending_settlement','uncertain_settlement','pending_projection','unclassified_policy'] as const;
</script>

<template>
  <Tabs default-value="comparison" class="min-w-0" data-statistics-evidence>
    <TabsList class="mb-3 max-w-full">
      <TabsTrigger value="comparison">{{ t('operationsStatistics.comparisonTab') }}</TabsTrigger>
      <TabsTrigger value="quality">{{ t('operationsStatistics.qualityTab') }}</TabsTrigger>
      <TabsTrigger value="money">{{ t('operationsStatistics.moneyTab') }}</TabsTrigger>
    </TabsList>
    <TabsContent value="comparison">
  <section class="rounded-lg border border-border bg-background p-4" data-statistics-comparison>
    <h2 class="text-sm font-semibold">{{ t('operationsStatistics.comparison') }}</h2>
    <dl class="mt-3 grid gap-2 text-xs sm:grid-cols-2">
      <div><dt class="text-muted-foreground">{{ t('operationsStatistics.currentPeriod') }}</dt><dd class="mt-1 break-words">{{ range(page.current.range.start_ms,page.current.range.end_ms) }} · {{ page.timezone }}</dd></div>
      <div><dt class="text-muted-foreground">{{ t('operationsStatistics.previousPeriod') }}</dt><dd class="mt-1 break-words">{{ page.previous ? range(page.previous.range.start_ms,page.previous.range.end_ms) : t('operationsStatistics.previousUnavailable') }}</dd></div>
    </dl>
    <p class="mt-2 text-xs text-muted-foreground">{{ t('operationsStatistics.fixedComparison') }}</p>
    <p v-if="!page.comparison.comparable" class="mt-2 text-xs" data-comparison-unavailable>{{ t('operationsStatistics.notComparable') }} {{ page.comparison.reasons.map(reason=>t(`operationsStatistics.comparisonReasons.${reason}`)).join(' · ') }}</p>
    <div class="mt-3 grid gap-3 sm:grid-cols-3">
      <div v-for="change in changes" :key="change.key" :data-comparison-metric="change.key" class="rounded-md bg-muted/50 p-3">
        <p class="text-xs text-muted-foreground">{{ change.label }}</p>
        <p class="mt-1 break-all text-sm font-medium tabular-nums">{{ change.value.absolute ?? t('operationsStatistics.noComparison') }}<span v-if="change.value.percent" class="ml-2">{{ change.value.percent }}</span></p>
        <p v-if="change.value.unavailable" class="mt-1 text-xs text-muted-foreground">{{ t(`operationsStatistics.changeReasons.${change.value.unavailable}`) }}</p>
      </div>
    </div>
    <Collapsible v-if="page.comparison.length_differs || Object.values(page.comparison.adjustments).some(Boolean)" class="mt-3 text-xs" data-calendar-adjustments>
      <CollapsibleTrigger class="font-medium">{{ t('operationsStatistics.calendarAdjustments') }}</CollapsibleTrigger><CollapsibleContent>
      <ul class="mt-2 grid gap-1 text-muted-foreground">
        <li v-for="key in (['ambiguous_offset_resolved','nonexistent_time_shifted','end_clamped_to_period','length_differs'] as const)" v-show="page.comparison.adjustments[key]" :key="key">{{ t(`operationsStatistics.adjustments.${key}`) }}</li>
      </ul>
    </CollapsibleContent></Collapsible>
  </section>

  </TabsContent><TabsContent value="quality">
  <section class="rounded-lg border border-border bg-background p-4" data-statistics-quality>
    <h2 class="text-sm font-semibold">{{ t('operationsStatistics.quality') }}</h2>
    <p class="mt-2 text-xs text-muted-foreground">{{ t(page.view === 'COMPONENT' ? 'operationsStatistics.componentQuality' : 'operationsStatistics.qualityScope') }}</p>
    <template v-if="page.view === 'REQUEST'">
      <div class="mt-3 grid gap-3 lg:grid-cols-3">
        <div v-for="timing in timings" :key="timing.key" class="min-w-0 rounded-md border border-border p-3" :data-quality-metric="timing.key">
          <h3 class="text-xs font-semibold">{{ t(`operationsStatistics.timings.${timing.key}`) }}</h3>
          <p class="mt-1 text-xs text-muted-foreground">{{ t(`operationsStatistics.timingDefinitions.${timing.key}`) }}</p>
          <dl class="mt-3 grid gap-2 text-xs">
            <div class="flex justify-between gap-2"><dt>{{ t('operationsStatistics.mean') }}</dt><dd class="text-right tabular-nums">{{ timing.mean }}</dd></div>
            <div v-for="q in (['p95','p99'] as const)" :key="q" class="flex justify-between gap-2"><dt>{{ q.toUpperCase() }}</dt><dd class="text-right tabular-nums">{{ timing[q]?.text ?? unavailable() }}<span v-if="timing[q]?.unstable" class="block text-muted-foreground">{{ t('operationsStatistics.lowSample') }}</span><span v-if="timing[q]?.overflow" class="block text-muted-foreground">{{ t('operationsStatistics.overflow') }}</span></dd></div>
          </dl>
          <p class="mt-3 text-xs text-muted-foreground">{{ t('operationsStatistics.samples', {valid:integer(timing.metric.valid_samples),missing:integer(timing.metric.missing_samples),na:integer(timing.metric.not_applicable_samples)}) }}</p>
        </div>
      </div>
      <p class="mt-2 text-xs text-muted-foreground">{{ t('operationsStatistics.quantileDefinition') }}</p>
      <div class="mt-3 grid gap-3 sm:grid-cols-2">
        <div class="text-xs"><h3 class="font-semibold">{{ t('operationsStatistics.outputRate') }}</h3><p class="mt-1 tabular-nums">{{ outputRate === null ? unavailable() : `${outputRate} Token/s` }}</p><p class="mt-1 text-muted-foreground">{{ t('operationsStatistics.outputRateDefinition') }}</p><p class="mt-1 text-muted-foreground">{{ t('operationsStatistics.samples', {valid:integer(page.current.totals.quality.output_rate.valid_samples),missing:integer(page.current.totals.quality.output_rate.missing_samples),na:integer(page.current.totals.quality.output_rate.not_applicable_samples)}) }}</p></div>
        <div class="text-xs"><h3 class="font-semibold">{{ t('homeStats.cards.cache') }}</h3><p class="mt-1 tabular-nums">{{ cache ?? unavailable() }}</p><p class="mt-1 text-muted-foreground">{{ t('operationsStatistics.cacheDefinition') }}</p></div>
      </div>
    </template>
  </section>

  </TabsContent><TabsContent value="money">
  <section class="rounded-lg border border-border bg-background p-4" data-statistics-money-coverage>
    <h2 class="text-sm font-semibold">{{ t('usageStatistics.metrics.' + page.metric) }} · {{ t('homeStats.coverage') }}</h2>
    <p class="mt-2 text-xs text-muted-foreground">{{ t(`operationsStatistics.moneyDefinitions.${page.metric}`) }}</p>
    <dl class="mt-3 grid gap-3 text-xs sm:grid-cols-2 xl:grid-cols-4">
      <div><dt class="text-muted-foreground">{{ t('homeStats.knownUsd') }}</dt><dd class="mt-1 break-all font-medium tabular-nums">{{ money.known_usd_components === 0 && !money.complete ? unavailable() : formatPicoAmountString(money.known_usd_picos,'USD') }}</dd></div>
      <div><dt class="text-muted-foreground">{{ t('operationsStatistics.originalCurrencies') }}</dt><dd class="mt-1"><span v-for="amount in currencies" :key="amount.currency" class="block break-all tabular-nums">{{ amount.value }}</span><span v-if="!currencies.length">{{ unavailable() }}</span></dd></div>
      <div><dt class="text-muted-foreground">{{ t('operationsStatistics.affectedRequests') }}</dt><dd class="mt-1 tabular-nums">{{ integer(money.affected_requests) }}</dd></div>
      <div><dt class="text-muted-foreground">{{ t('operationsStatistics.affectedComponents') }}</dt><dd class="mt-1 tabular-nums">{{ integer(money.affected_components) }}</dd></div>
    </dl>
    <p class="mt-2 text-xs text-muted-foreground">{{ t('operationsStatistics.currencyDefinition') }}</p>
    <Collapsible class="mt-3 text-xs" data-money-gap-details>
      <CollapsibleTrigger class="font-medium">{{ t('operationsStatistics.gaps') }} · {{ t(money.complete?'homeStats.complete':'homeStats.partial') }}</CollapsibleTrigger><CollapsibleContent>
      <p class="mt-2 text-muted-foreground">{{ t('operationsStatistics.gapOverlap') }}</p>
      <dl class="mt-3 grid gap-2 sm:grid-cols-2">
        <div v-for="key in gapKeys" :key="key" class="flex justify-between gap-3"><dt>{{ t(`operationsStatistics.gapKinds.${key}`) }}</dt><dd class="text-right tabular-nums">{{ t('operationsStatistics.gapCounts', {requests:integer(money.request_gaps[key]),components:integer(money.component_gaps[key])}) }}</dd></div>
      </dl>
    </CollapsibleContent></Collapsible>
    <Collapsible v-model:open="maintenanceOpen" class="mt-4 border-t border-border pt-3 text-xs" data-cost-maintenance-trigger>
      <CollapsibleTrigger class="font-medium">{{ t('operationsStatistics.maintenance') }}</CollapsibleTrigger><CollapsibleContent>
      <p class="mt-2 text-muted-foreground">{{ t('operationsStatistics.maintenanceScope') }}</p>
      <CostAnalysisMaintenance v-if="maintenanceOpen" class="mt-3" :initial-range="page.current.range" :record-query="Object.fromEntries(recordDrilldownQuery(page))" />
    </CollapsibleContent></Collapsible>
  </section>
  </TabsContent></Tabs>
</template>
