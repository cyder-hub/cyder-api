<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { reactive } from "vue";
import { ExternalLink } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import type { FxCurrentRatePoint, FxCurrentRates } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  derivationLabelKey,
  formatFxDecimal,
  formatFxRatio,
} from "../composables/fxRateState";

const props = withDefaults(
  defineProps<{
    rates: FxCurrentRates | null;
    loading: boolean;
    error: string;
    compact?: boolean;
    showHistory?: boolean;
  }>(),
  { compact: false, showHistory: true },
);
defineEmits<{ retry: [] }>();

const { t, locale } = useI18n();
const historyOpen = reactive<Record<string, boolean>>({});

function ratio(point: FxCurrentRatePoint): string {
  return formatFxRatio(point.rate_numerator, point.rate_denominator);
}

function decimal(point: FxCurrentRatePoint): string {
  return formatFxDecimal(point.rate_numerator, point.rate_denominator);
}

function timestamp(value: number | null | undefined): string {
  return value == null
    ? t("common.notAvailable")
    : formatTimestamp(value, locale.value) || t("common.notAvailable");
}

function factLink(point: FxCurrentRatePoint) {
  return {
    name: RouteName.Settings,
    query: { fact_id: String(point.fact_id) },
    hash: "#fx-rate",
  };
}

function pointAriaLabel(pair: string, point: FxCurrentRatePoint): string {
  return t("fxRatePage.current.exactRate", { pair, ratio: ratio(point) });
}
</script>

<template>
  <section
    data-fx-current-rates
    class="overflow-hidden rounded-xl border border-gray-200 bg-white"
    :class="props.compact ? 'border-x-0 rounded-none border-y border-gray-200' : ''"
  >
    <div class="flex flex-col gap-2 border-b border-gray-100 px-4 py-4 sm:flex-row sm:items-start sm:justify-between sm:px-6">
      <div>
        <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.current.title") }}</h2>
        <p class="mt-1 text-xs leading-5 text-gray-500">{{ t("fxRatePage.current.description") }}</p>
      </div>
      <p v-if="rates" class="shrink-0 text-xs text-gray-500">
        {{ t("fxRatePage.current.asOf", { time: timestamp(rates.as_of) }) }}
      </p>
    </div>

    <div v-if="loading && !rates" class="grid grid-cols-1 gap-3 p-4 sm:grid-cols-2 sm:p-6 lg:grid-cols-4" aria-busy="true">
      <div v-for="currency in ['CNY', 'EUR', 'JPY', 'GBP']" :key="currency" class="h-32 animate-pulse rounded-lg bg-gray-100" />
    </div>
    <div v-else-if="error && !rates" class="flex flex-col gap-3 p-4 sm:flex-row sm:items-center sm:justify-between sm:p-6">
      <p class="text-sm text-red-700">{{ t("fxRatePage.current.loadFailed") }}</p>
      <Button size="sm" variant="outline" class="w-full sm:w-auto" @click="$emit('retry')">{{ t("common.retry") }}</Button>
    </div>
    <div v-else-if="rates" class="grid grid-cols-1 gap-3 p-4 sm:grid-cols-2 sm:p-6 lg:grid-cols-4">
      <article
        v-for="pair in rates.pairs"
        :key="pair.quote_currency"
        :data-fx-pair="pair.quote_currency"
        class="min-w-0 rounded-lg border border-gray-100 bg-gray-50/60 p-3"
      >
        <div class="flex items-center justify-between gap-2">
          <h3 class="font-mono text-sm font-semibold text-gray-900">{{ pair.base_currency }} / {{ pair.quote_currency }}</h3>
          <Badge v-if="pair.status === 'AVAILABLE'" variant="outline" class="text-[10px]">{{ t("fxRatePage.current.available") }}</Badge>
          <Badge v-else variant="outline" class="border-amber-200 bg-amber-50 text-[10px] text-amber-800">{{ t("fxRatePage.current.missing") }}</Badge>
        </div>

        <div v-if="pair.current" class="mt-3">
          <Popover>
            <PopoverTrigger as-child>
              <button
                type="button"
                class="block max-w-full rounded-md text-left outline-none focus-visible:ring-2 focus-visible:ring-gray-400 focus-visible:ring-offset-2"
                :title="ratio(pair.current)"
                :aria-label="pointAriaLabel(`${pair.base_currency}/${pair.quote_currency}`, pair.current)"
              >
                <span class="block break-all font-mono text-xl font-semibold tracking-tight text-gray-950" data-fx-current-decimal>{{ decimal(pair.current) }}</span>
                <span class="mt-1 block text-[11px] text-gray-500">{{ t("fxRatePage.current.clickForExact") }}</span>
              </button>
            </PopoverTrigger>
            <PopoverContent align="start" class="w-80 space-y-3 border-gray-200 bg-white p-3">
              <div>
                <p class="text-xs font-medium text-gray-500">{{ t("fxRatePage.current.exactRatio") }}</p>
                <p class="mt-1 break-all font-mono text-sm text-gray-900">{{ ratio(pair.current) }}</p>
              </div>
              <dl class="grid grid-cols-2 gap-2 text-xs">
                <div><dt class="text-gray-400">{{ t("fxRatePage.current.observedAt") }}</dt><dd class="mt-0.5 text-gray-800">{{ timestamp(pair.current.observed_at) }}</dd></div>
                <div><dt class="text-gray-400">{{ t("fxRatePage.current.effectiveAt") }}</dt><dd class="mt-0.5 text-gray-800">{{ timestamp(pair.current.effective_at) }}</dd></div>
                <div><dt class="text-gray-400">{{ t("fxRatePage.current.source") }}</dt><dd class="mt-0.5 text-gray-800">{{ pair.current.source.toUpperCase() }}</dd></div>
                <div><dt class="text-gray-400">{{ t("fxRatePage.current.derivation") }}</dt><dd class="mt-0.5 text-gray-800">{{ t(derivationLabelKey(pair.current.derivation)) }}</dd></div>
              </dl>
              <RouterLink :to="factLink(pair.current)" class="inline-flex items-center gap-1 text-xs font-medium text-gray-700 underline underline-offset-4 hover:text-gray-950" data-fx-fact-link>
                {{ t("fxRatePage.current.viewFact", { id: pair.current.fact_id }) }}
                <ExternalLink class="h-3 w-3" />
              </RouterLink>
            </PopoverContent>
          </Popover>
          <dl class="mt-3 space-y-1 text-xs text-gray-500">
            <div class="flex items-center justify-between gap-2"><dt>{{ t("fxRatePage.current.observedAt") }}</dt><dd class="text-right text-gray-700">{{ timestamp(pair.current.observed_at) }}</dd></div>
            <div class="flex items-center justify-between gap-2"><dt>{{ t("fxRatePage.current.source") }}</dt><dd class="text-right text-gray-700">{{ pair.current.source.toUpperCase() }}</dd></div>
          </dl>
        </div>
        <p v-else class="mt-4 rounded-md border border-dashed border-amber-200 px-3 py-4 text-sm text-amber-800">{{ t("fxRatePage.current.noValue") }}</p>

        <Collapsible v-if="props.showHistory" :open="historyOpen[pair.quote_currency] ?? false" class="mt-3 border-t border-gray-200 pt-3" @update:open="historyOpen[pair.quote_currency] = $event">
          <CollapsibleTrigger class="text-xs font-medium text-gray-700" :data-fx-history-trigger="pair.quote_currency">
            <span>{{ t("fxRatePage.current.history", { count: pair.history.length }) }}</span>
          </CollapsibleTrigger>
          <CollapsibleContent>
            <ol class="mt-3 space-y-2" :aria-label="t('fxRatePage.current.history', { count: pair.history.length })">
              <li v-for="point in pair.history" :key="point.fact_id" class="rounded-md border border-gray-100 bg-white p-2 text-xs">
                <div class="flex items-start justify-between gap-2">
                  <Popover>
                    <PopoverTrigger as-child>
                      <button type="button" class="max-w-[70%] break-all text-left font-mono text-gray-800 underline decoration-dotted underline-offset-4 outline-none focus-visible:ring-2 focus-visible:ring-gray-400" :title="ratio(point)" :aria-label="pointAriaLabel(`${pair.base_currency}/${pair.quote_currency}`, point)">{{ decimal(point) }}</button>
                    </PopoverTrigger>
                    <PopoverContent align="start" class="w-72 space-y-2 border-gray-200 bg-white p-3">
                      <p class="text-xs font-medium text-gray-500">{{ t("fxRatePage.current.exactRatio") }}</p>
                      <p class="break-all font-mono text-sm text-gray-900">{{ ratio(point) }}</p>
                      <RouterLink :to="factLink(point)" class="inline-flex items-center gap-1 text-xs font-medium text-gray-700 underline underline-offset-4" data-fx-fact-link>{{ t("fxRatePage.current.viewFact", { id: point.fact_id }) }}<ExternalLink class="h-3 w-3" /></RouterLink>
                    </PopoverContent>
                  </Popover>
                  <span class="shrink-0 text-right text-gray-500">{{ timestamp(point.observed_at) }}</span>
                </div>
                <p class="mt-1 text-[11px] text-gray-500">{{ point.source.toUpperCase() }} · {{ t(derivationLabelKey(point.derivation)) }}</p>
              </li>
            </ol>
          </CollapsibleContent>
        </Collapsible>
      </article>
    </div>
  </section>
</template>
