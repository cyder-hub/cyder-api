<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { computed } from "vue";
import type { EChartsOption } from "echarts";
import ECharts from "@/components/ECharts.vue";
import HelpHint from "@/components/HelpHint.vue";
import TokenAmount from "@/components/TokenAmount.vue";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { zeroFilledSeries } from "@/utils/statisticsPresentation";

const props = defineProps<{
  title: string; value: string | null; tokens?: boolean; hint?: string; emptyText?: string;
  details: { label: string; value: string | null; tokens?: boolean; hint?: string }[];
  series: (number | null)[];
}>();
const { t } = useI18n();
const option = computed<EChartsOption>(() => {
  const values = zeroFilledSeries(props.series);
  return {
    animation: false, color: ["#525252"],
    grid: { left: 2, right: 2, top: 8, bottom: 6 },
    xAxis: { type: "category", show: false, data: values.map((_, index) => index) },
    yAxis: { type: "value", show: false, min: 0, max: values.every(value => value === 0) ? 1 : undefined },
    series: [{ type: "line", showSymbol: false, data: values, lineStyle: { width: 1.5 }, areaStyle: { opacity: 0.04 } }],
    tooltip: { show: false },
  };
});
</script>

<template>
  <Card class="min-w-0 gap-4 py-4 shadow-none">
    <CardHeader class="gap-2 px-4">
      <div class="flex items-center gap-1.5">
        <CardTitle class="text-xs font-medium text-muted-foreground">{{ title }}</CardTitle>
        <HelpHint v-if="hint" :label="title" :content="hint" class="size-5" />
      </div>
      <div class="min-w-0 break-words text-2xl font-semibold tracking-tight tabular-nums">
        <TokenAmount v-if="tokens" :value="value" :hint="hint" />
        <span v-else>{{ value ?? emptyText ?? t('homeStats.noValidData') }}</span>
      </div>
    </CardHeader>
    <CardContent class="grid min-w-0 grid-cols-[minmax(0,1.2fr)_minmax(0,1fr)] items-end gap-3 px-4">
      <dl class="flex min-w-0 flex-col gap-2 text-xs">
        <div v-for="(detail, index) in details" :key="index" class="flex min-w-0 flex-wrap justify-between gap-x-2 gap-y-1">
          <dt class="text-muted-foreground">{{ detail.label }}</dt>
          <dd class="min-w-0 break-words text-right font-medium tabular-nums">
            <TokenAmount v-if="detail.tokens" :value="detail.value" :hint="detail.hint" />
            <span v-else>{{ detail.value ?? emptyText ?? t('homeStats.noValidData') }}</span>
          </dd>
        </div>
      </dl>
      <div class="h-28 min-w-0" data-metric-chart><ECharts class="size-full" :option="option" /></div>
    </CardContent>
  </Card>
</template>
