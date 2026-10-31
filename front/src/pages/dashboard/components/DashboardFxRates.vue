<script setup lang="ts">
import { useAppI18n } from "@/i18n";
import type { FxCurrentRates } from "@/services/types";
import type { AdminReadIssue } from "@/composables/adminStatisticsRead";
import HelpHint from "@/components/HelpHint.vue";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import { Skeleton } from "@/components/ui/skeleton";
import { formatTimestamp } from "@/utils/datetime";
import { formatFxDecimal, formatFxRatio, fxSourceLabelKey } from "@/pages/fx-rate/composables/fxRateState";
defineProps<{rates:FxCurrentRates|null;loading:boolean;issue:AdminReadIssue|null}>();
const emit=defineEmits<{retry:[]}>();
const {t,locale}=useAppI18n();
</script>
<template>
  <div class="min-w-0" data-fx-current-rates>
    <dt class="text-xs text-muted-foreground">USD / CNY</dt>
    <dd class="mt-1 text-xl font-semibold tabular-nums">
      <Skeleton v-if="loading" class="h-7 w-20" />
      <AdminReadNotice v-else-if="issue" :issue="issue" @retry="emit('retry')" />
      <HelpHint v-else-if="rates?.current" text :label="t('fxRatePage.current.title')" class="h-auto w-auto p-0 text-foreground hover:bg-transparent" content-class="flex flex-col gap-3 text-xs">
        <template #icon><span data-fx-current-decimal>{{formatFxDecimal(rates.current.rate_numerator,rates.current.rate_denominator)}}</span></template>
        <dl class="grid gap-2">
          <div><dt class="text-muted-foreground">{{t('fxRatePage.current.exactRatio')}}</dt><dd class="break-all font-mono">{{formatFxRatio(rates.current.rate_numerator,rates.current.rate_denominator)}}</dd></div>
          <div v-if="rates.inverse"><dt class="text-muted-foreground">CNY / USD</dt><dd class="break-all font-mono">{{formatFxRatio(rates.inverse.rate_numerator,rates.inverse.rate_denominator)}}</dd></div>
          <div><dt class="text-muted-foreground">{{t('fxRatePage.current.source')}}</dt><dd>{{t(fxSourceLabelKey(rates.current.source))}}</dd></div>
          <div><dt class="text-muted-foreground">{{t('fxRatePage.current.effectiveAt')}}</dt><dd>{{formatTimestamp(rates.current.effective_at,locale)}}</dd></div>
          <div v-if="rates.current.provider_date"><dt class="text-muted-foreground">{{t('fxRatePage.facts.providerDate')}}</dt><dd>{{rates.current.provider_date}}</dd></div>
        </dl>
      </HelpHint>
      <HelpHint v-else text :label="t('fxRatePage.current.title')" :content="t('fxRatePage.availability.initialize')" class="h-auto w-auto p-0 text-sm text-foreground hover:bg-transparent"><template #icon>{{t('adminStatistics.uninitialized')}}</template></HelpHint>
    </dd>
  </div>
</template>
