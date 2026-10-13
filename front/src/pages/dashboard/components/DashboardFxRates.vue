<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { Loader2,RefreshCw } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { useAppI18n } from "@/i18n";
import { onAccountScopeChange } from "@/services/accountScope";

import { getCurrentFxRates } from "@/services/fxRates";
import type { FxCurrentRates } from "@/services/types";
import FxCurrentRatesPanel from "@/pages/fx-rate/components/FxCurrentRatesPanel.vue";

const rates = ref<FxCurrentRates | null>(null);
const loading = ref(false);
const error = ref("");
const {t}=useAppI18n();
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
  <div class="min-w-0 space-y-3"><div class="flex justify-end"><Button variant="outline" size="sm" :disabled="loading" data-fx-refresh @click="load"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button></div>
  <p v-if="error" role="alert" class="text-sm text-destructive">{{t('fxRatePage.current.loadFailed')}}</p>
  <FxCurrentRatesPanel
    :rates="rates"
    :loading="loading"
    :error="error"
    compact
    :show-history="false"
    @retry="load"
  />
  </div>
</template>
