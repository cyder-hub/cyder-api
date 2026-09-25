<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";

import { getCurrentFxRates } from "@/services/fxRates";
import type { FxCurrentRates } from "@/services/types";
import FxCurrentRatesPanel from "@/pages/fx-rate/components/FxCurrentRatesPanel.vue";

const rates = ref<FxCurrentRates | null>(null);
const loading = ref(true);
const error = ref("");
let generation = 0;
let active: AbortController | null = null;
let timer: number | null = null;

async function load(): Promise<void> {
  if (document.visibilityState !== "visible") return;
  active?.abort();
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

function onVisibilityChange() {
  if (document.visibilityState === "visible") {
    void load();
  } else {
    active?.abort();
    active = null;
    generation += 1;
    loading.value = false;
  }
}

onMounted(() => {
  void load();
  timer = window.setInterval(() => {
    if (document.visibilityState === "visible") void load();
  }, 60_000);
  document.addEventListener("visibilitychange", onVisibilityChange);
});
onUnmounted(() => {
  active?.abort();
  generation += 1;
  if (timer !== null) window.clearInterval(timer);
  document.removeEventListener("visibilitychange", onVisibilityChange);
});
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
