<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { Button } from "@/components/ui/button";
import { useAppI18n } from "@/i18n";
import { onAccountScopeChange } from "@/services/accountScope";

import { getCurrentFxRates } from "@/services/fxRates";
import type { FxCurrentRates } from "@/services/types";
import HelpHint from "@/components/HelpHint.vue";
import { Skeleton } from "@/components/ui/skeleton";
import { RouteName } from "@/router/route-names";
import { formatTimestamp } from "@/utils/datetime";
import { formatFxDecimal, formatFxRatio, fxSourceLabelKey } from "@/pages/fx-rate/composables/fxRateState";

const rates = ref<FxCurrentRates | null>(null);
const loading = ref(false);
const error = ref("");
const {t,locale}=useAppI18n();
let generation = 0;
let active: AbortController | null = null;

async function load(): Promise<void> {
  if (document.visibilityState !== "visible" || active) return;
  const controller = new AbortController();
  active = controller;
  const current = ++generation;
  loading.value = true;
  error.value = "";
  try {
    const result = await getCurrentFxRates(controller.signal);
    if (current === generation && !controller.signal.aborted) rates.value = result;
  } catch {
    if (current === generation && !controller.signal.aborted) error.value = "load-failed";
  } finally {
    if (current === generation) {
      active = null;
      loading.value = false;
    }
  }
}

const stopScope=onAccountScopeChange(()=>{active?.abort();active=null;generation++;rates.value=null;loading.value=false;error.value="";});
onMounted(() => {void load();});
onUnmounted(() => {
  active?.abort();
  generation += 1;
  stopScope();
});
</script>

<template>
  <div class="min-w-0" data-fx-current-rates>
    <dt class="text-xs text-muted-foreground">USD / CNY</dt>
    <dd class="mt-1 text-xl font-semibold tabular-nums">
      <Skeleton v-if="loading && !rates" class="h-7 w-20" />
      <HelpHint v-else-if="rates?.current" text :label="t('fxRatePage.current.title')" class="h-auto w-auto p-0 text-foreground hover:bg-transparent" content-class="flex flex-col gap-3 text-xs">
        <template #icon><span data-fx-current-decimal>{{ formatFxDecimal(rates.current.rate_numerator, rates.current.rate_denominator) }}</span></template>
        <dl class="grid gap-2">
          <div><dt class="text-muted-foreground">{{ t('fxRatePage.current.exactRatio') }}</dt><dd class="break-all font-mono">{{ formatFxRatio(rates.current.rate_numerator, rates.current.rate_denominator) }}</dd></div>
          <div v-if="rates.inverse"><dt class="text-muted-foreground">CNY / USD</dt><dd class="break-all font-mono">{{ formatFxRatio(rates.inverse.rate_numerator, rates.inverse.rate_denominator) }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t('fxRatePage.current.source') }}</dt><dd>{{ t(fxSourceLabelKey(rates.current.source)) }}</dd></div>
          <div><dt class="text-muted-foreground">{{ t('fxRatePage.current.effectiveAt') }}</dt><dd>{{ formatTimestamp(rates.current.effective_at, locale) }}</dd></div>
          <div v-if="rates.current.provider_date"><dt class="text-muted-foreground">{{ t('fxRatePage.facts.providerDate') }}</dt><dd>{{ rates.current.provider_date }}</dd></div>
        </dl>
        <RouterLink :to="{ name: RouteName.Settings, query: {fact_id:String(rates.current.id)}, hash: '#fx-rate' }" class="underline underline-offset-4" data-fx-fact-link>{{ t('fxRatePage.current.viewFact', {id:rates.current.id}) }}</RouterLink>

      </HelpHint>
      <Button v-else-if="error" variant="ghost" size="sm" class="px-0" :disabled="loading" @click="load">{{ t('common.retry') }}</Button>
      <HelpHint v-else text :label="t('fxRatePage.current.title')" :content="t('fxRatePage.availability.initialize')" class="h-auto w-auto p-0 text-foreground hover:bg-transparent"><template #icon>/</template></HelpHint>
    </dd>
  </div>
</template>
