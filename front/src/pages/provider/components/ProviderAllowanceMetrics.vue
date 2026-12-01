<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watchEffect } from "vue";
import { useI18n } from "vue-i18n";
import type { AllowanceMetric } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { cn } from "@/utils/cn";
import { allowanceErrorKey, presentAllowanceMetric } from "../composables/providerAllowancePresentation";
const props = defineProps<{ metrics: AllowanceMetric[]; compact?: boolean }>();
const { t, locale } = useI18n();
const now = ref(Date.now());
let resetTimer: ReturnType<typeof setTimeout> | undefined;
watchEffect(() => {
  clearTimeout(resetTimer);
  const resets = props.metrics.flatMap(metric => metric.kind === "WINDOW" && metric.data?.reset_state === "KNOWN" && metric.data.resets_at !== null && metric.data.resets_at > now.value ? [metric.data.resets_at] : []);
  if (resets.length) resetTimer = setTimeout(() => { now.value = Date.now(); }, Math.min(2_147_483_647, Math.max(1, Math.min(...resets) - Date.now())));
});
onBeforeUnmount(() => clearTimeout(resetTimer));
const rows = computed(() => props.metrics.map(metric => {
  const view = presentAllowanceMetric(metric, now.value);
  // The reset label already explains this optional field error precisely.
  const errorKey = metric.error && !(view.resetKey === "providerPage.balance.resetInvalid" && metric.error.code === "INVALID_RESPONSE") ? allowanceErrorKey(metric.error) : null;
  return { metric, view, errorKey };
}));
const visibleRows = computed(() => {
  if (!props.compact) return rows.value;
  const hasBalance = rows.value.some(({ metric, view }) => metric.kind === "MONEY" && metric.scope === "ACCOUNT" && view.value !== null);
  return rows.value.filter(({ metric, view }) => !(metric.kind === "POINTS" && view.value === "0") && (!hasBalance || metric.kind !== "MONEY" || metric.scope !== "KEY"));
});
</script>
<template>
  <div :class="cn('flex min-w-0 flex-col whitespace-normal text-xs', compact ? 'gap-1.5' : 'gap-4')">
    <p v-if="!rows.length" class="text-muted-foreground">{{ t('providerPage.balance.unknown') }}</p>
    <div v-for="({ metric, view, errorKey }, index) in visibleRows" :key="index" :data-allowance-metric="metric.metric_id" :class="cn('min-w-0', compact ? 'flex items-center gap-2' : 'flex flex-col gap-1')">
      <div :class="cn('flex min-w-0', compact ? 'flex-1 items-center gap-1' : 'flex-wrap items-baseline justify-between gap-x-3 gap-y-1', compact && view.namedMoneyPool && 'flex-wrap')">
        <span v-if="!compact || view.namedMoneyPool || metric.kind !== 'MONEY' || metric.scope === 'KEY'" :class="cn('text-muted-foreground', compact && !view.namedMoneyPool && 'min-w-0 truncate')">{{ t(view.labelKey) }}</span>
        <span :class="cn('break-all font-mono tabular-nums', compact && view.width !== null && 'shrink-0 whitespace-nowrap')">{{ view.value ?? t(view.stateKey) }}<span v-if="view.unitKey && !compact" class="ml-1 font-sans">{{ t(view.unitKey) }}</span></span>
      </div>
      <div v-if="view.width !== null" role="meter" :aria-label="t(view.labelKey)" :aria-valuenow="view.width" :aria-valuemin="0" :aria-valuemax="100" :class="cn('h-1.5 overflow-hidden rounded-full bg-muted', compact && 'w-12 shrink-0')">
        <div class="h-full bg-foreground/70" :style="{ width: `${view.width}%` }" />
      </div>
      <template v-if="!compact">
        <div v-if="view.categories.length" class="flex flex-wrap gap-x-4 gap-y-1 text-muted-foreground">
          <span v-for="(category, categoryIndex) in view.categories" :key="categoryIndex" class="min-w-0">{{ t(category.labelKey) }} <span class="break-all font-mono tabular-nums">{{ category.value }}</span></span>
        </div>
        <p v-if="view.resetsAt !== null" class="text-muted-foreground">{{ t('providerPage.balance.resetsAt', { time: formatTimestamp(view.resetsAt, locale) }) }}</p>
        <p v-else-if="view.resetKey" class="text-muted-foreground">{{ t(view.resetKey) }}</p>
        <p v-if="view.expired" class="text-amber-700">{{ t('providerPage.balance.resetPassed') }}</p>
        <p v-if="view.limited" class="text-amber-700">{{ t('providerPage.balance.upstreamLimited') }}</p>
        <p v-if="errorKey" role="alert" class="text-red-700">{{ t(errorKey) }}</p>
      </template>
    </div>
  </div>
</template>
