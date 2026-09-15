<script setup lang="ts">
import { onMounted, ref } from "vue";

import { getCurrentFxRates } from "@/services/fxRates";
import type { FxCurrentRates } from "@/services/types";
import FxCurrentRatesPanel from "@/pages/fx-rate/components/FxCurrentRatesPanel.vue";

const rates = ref<FxCurrentRates | null>(null);
const loading = ref(true);
const error = ref("");
let generation = 0;

async function load(): Promise<void> {
  const current = ++generation;
  loading.value = true;
  error.value = "";
  try {
    const result = await getCurrentFxRates();
    if (current === generation) rates.value = result;
  } catch {
    if (current === generation) error.value = "load-failed";
  } finally {
    if (current === generation) loading.value = false;
  }
}

onMounted(() => void load());
</script>

<template>
  <FxCurrentRatesPanel
    :rates="rates"
    :loading="loading"
    :error="error"
    compact
    :show-history="false"
    @retry="load"
  />
</template>
