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
  <div
    class="col-span-2 min-w-0 bg-gray-50/50 px-4 py-3.5 sm:col-span-3 sm:px-5 sm:py-4 lg:col-span-2"
    data-fx-current-rates
  >
    <div class="flex items-center justify-between gap-2">
      <dt class="text-xs font-medium text-gray-500">USD / CNY</dt>
      <span
        v-if="!loading && rates?.current"
        class="rounded-full border border-gray-200/80 bg-white px-2 py-0.5 text-[11px] font-medium text-gray-600"
      >
        {{ t(fxSourceLabelKey(rates.current.source)) }}
      </span>
    </div>

    <dd class="mt-1.5 flex min-h-8 flex-wrap items-baseline justify-between gap-x-3 gap-y-1 text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
      <Skeleton v-if="loading" class="h-7 w-24" />
      <AdminReadNotice v-else-if="issue" :issue="issue" class="my-0 w-full" @retry="emit('retry')" />
      <template v-else-if="rates?.current">
        <HelpHint
          text
          :label="t('fxRatePage.current.title')"
          align="start"
          class="h-auto w-auto p-0 text-gray-900 underline decoration-gray-300 decoration-dashed underline-offset-[5px] hover:bg-transparent hover:decoration-gray-500"
          content-class="w-72 space-y-2.5 text-xs"
        >
          <template #icon>
            <span data-fx-current-decimal>{{ formatFxDecimal(rates.current.rate_numerator, rates.current.rate_denominator) }}</span>
          </template>
          <dl class="grid gap-2">
            <div>
              <dt class="text-[11px] text-gray-400">{{ t('fxRatePage.current.exactRatio') }}</dt>
              <dd class="mt-0.5 break-all font-mono text-gray-800">{{ formatFxRatio(rates.current.rate_numerator, rates.current.rate_denominator) }}</dd>
            </div>
            <div v-if="rates.inverse">
              <dt class="text-[11px] text-gray-400">CNY / USD</dt>
              <dd class="mt-0.5 break-all font-mono text-gray-800">{{ formatFxRatio(rates.inverse.rate_numerator, rates.inverse.rate_denominator) }}</dd>
            </div>
            <div class="grid grid-cols-2 gap-2 border-t border-gray-100 pt-2">
              <div>
                <dt class="text-[11px] text-gray-400">{{ t('fxRatePage.current.source') }}</dt>
                <dd class="mt-0.5 text-gray-700">{{ t(fxSourceLabelKey(rates.current.source)) }}</dd>
              </div>
              <div v-if="rates.current.provider_date">
                <dt class="text-[11px] text-gray-400">{{ t('fxRatePage.facts.providerDate') }}</dt>
                <dd class="mt-0.5 font-mono text-gray-700">{{ rates.current.provider_date }}</dd>
              </div>
            </div>
            <div>
              <dt class="text-[11px] text-gray-400">{{ t('fxRatePage.current.effectiveAt') }}</dt>
              <dd class="mt-0.5 font-mono text-gray-700">{{ formatTimestamp(rates.current.effective_at, locale) }}</dd>
            </div>
          </dl>
        </HelpHint>
        <span class="font-mono text-[11px] font-normal text-gray-400">
          {{ formatTimestamp(rates.current.effective_at, locale) }}
        </span>
      </template>
      <HelpHint
        v-else
        text
        :label="t('fxRatePage.current.title')"
        :content="t('fxRatePage.availability.initialize')"
        class="h-auto w-auto p-0 text-sm font-medium text-amber-700 underline decoration-amber-300 decoration-dashed underline-offset-4 hover:bg-transparent"
      >
        <template #icon>{{ t('adminStatistics.uninitialized') }}</template>
      </HelpHint>
    </dd>
  </div>
</template>
