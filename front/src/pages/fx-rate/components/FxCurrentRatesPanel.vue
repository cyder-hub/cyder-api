<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { RouteName } from "@/router/route-names";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import type { FxCurrentRates } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { formatFxDecimal, formatFxRatio, fxSourceLabelKey } from "../composables/fxRateState";
withDefaults(defineProps<{ rates: FxCurrentRates | null; loading: boolean; error: string; compact?: boolean }>(), { compact: false });
defineEmits<{ retry: [] }>();
const { t, locale } = useI18n();
</script>

<template>
  <section data-fx-current-rates class="min-w-0 bg-white" :class="compact ? 'py-4' : 'rounded-xl border border-gray-200/80 p-4 sm:p-5'">
    <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.current.title") }}</h2>
    <Skeleton v-if="loading && !rates" class="mt-3 h-20 w-full" />
    <div v-else-if="error && !rates" class="mt-3 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <p class="text-sm text-destructive">{{ t("fxRatePage.current.loadFailed") }}</p>
      <Button size="sm" variant="outline" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="rates?.current" data-fx-pair="CNY" class="mt-3 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div class="min-w-0">
        <p class="text-xs text-muted-foreground">USD / CNY</p>
        <Popover>
          <PopoverTrigger as-child>
            <Button variant="ghost" class="mt-1 h-auto max-w-full justify-start p-0" :aria-label="t('fxRatePage.current.exactRate', { pair: 'USD/CNY', ratio: formatFxRatio(rates.current.rate_numerator, rates.current.rate_denominator) })">
              <span class="break-all font-mono text-xl" data-fx-current-decimal>{{ formatFxDecimal(rates.current.rate_numerator, rates.current.rate_denominator) }}</span>
            </Button>
          </PopoverTrigger>
          <PopoverContent align="start" class="flex w-80 flex-col gap-3">
            <p class="text-xs text-muted-foreground">{{ t("fxRatePage.current.exactRatio") }}</p>
            <p class="break-all font-mono text-sm">{{ formatFxRatio(rates.current.rate_numerator, rates.current.rate_denominator) }}</p>
            <template v-if="rates.inverse">
              <p class="text-xs text-muted-foreground">CNY / USD</p>
              <p class="break-all font-mono text-sm">{{ formatFxRatio(rates.inverse.rate_numerator, rates.inverse.rate_denominator) }}</p>
            </template>
            <RouterLink :to="{ name: RouteName.Settings, query: { fact_id: String(rates.current.id) }, hash: '#fx-rate' }" class="text-xs underline underline-offset-4" data-fx-fact-link>{{ t("fxRatePage.current.viewFact", { id: rates.current.id }) }}</RouterLink>
          </PopoverContent>
        </Popover>
      </div>
      <dl class="flex flex-col gap-2 text-xs">
        <div class="flex flex-wrap gap-2"><dt class="text-muted-foreground">{{ t("fxRatePage.current.source") }}</dt><dd>{{ t(fxSourceLabelKey(rates.current.source)) }}</dd></div>
        <div class="flex flex-wrap gap-2"><dt class="text-muted-foreground">{{ t("fxRatePage.current.effectiveAt") }}</dt><dd>{{ formatTimestamp(rates.current.effective_at, locale) }}</dd></div>
        <div v-if="rates.current.provider_date" class="flex flex-wrap gap-2"><dt class="text-muted-foreground">{{ t("fxRatePage.facts.providerDate") }}</dt><dd>{{ rates.current.provider_date }}</dd></div>
      </dl>
    </div>
    <p v-else-if="rates" class="mt-3 text-sm text-destructive" role="alert">{{ t("fxRatePage.availability.initialize") }}</p>
  </section>
</template>
