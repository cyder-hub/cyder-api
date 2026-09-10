<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { AlertTriangle, CheckCircle2, Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { getFxRateStatus } from "@/services/fxRates";
import type { FxRateStatus } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildFxHealthView } from "@/pages/fx-rate/composables/fxRateState";

const emit = defineEmits<{ openFx: [] }>();
const { t, locale } = useI18n();
const loading = ref(true);
const error = ref(false);
const status = ref<FxRateStatus | null>(null);
let generation = 0;
const view = computed(() =>
  status.value ? buildFxHealthView(status.value.health) : null,
);

async function refresh() {
  const current = ++generation;
  loading.value = true;
  error.value = false;
  try {
    const result = await getFxRateStatus();
    if (current === generation) status.value = result;
  } catch {
    if (current === generation) error.value = true;
  } finally {
    if (current === generation) loading.value = false;
  }
}

defineExpose({ refresh });
onMounted(() => void refresh());
</script>

<template>
  <section
    class="rounded-xl border bg-white"
    :class="view?.attention ? (status?.health === 'FETCH_FAILED' ? 'border-red-200' : 'border-amber-200') : 'border-gray-200'"
    aria-live="polite"
  >
    <div v-if="loading && !status" class="flex items-center px-4 py-5 sm:px-6"><Loader2 class="mr-2 h-4 w-4 animate-spin text-gray-400" /><span class="text-sm text-gray-500">{{ t("dashboard.fx.loading") }}</span></div>
    <div v-else-if="error && !status" class="flex flex-col gap-3 px-4 py-4 sm:flex-row sm:items-center sm:justify-between sm:px-6"><div class="flex gap-2 text-sm text-red-700"><AlertTriangle class="mt-0.5 h-4 w-4 shrink-0" /><span>{{ t("dashboard.fx.loadFailed") }}</span></div><Button size="sm" variant="outline" class="w-full sm:w-auto" @click="refresh">{{ t("common.retry") }}</Button></div>
    <div v-else-if="status && view" class="flex flex-col gap-4 px-4 py-4 sm:flex-row sm:items-center sm:justify-between sm:px-6" :class="view.attention ? (status.health === 'FETCH_FAILED' ? 'bg-red-50' : 'bg-amber-50') : ''">
      <div class="flex min-w-0 gap-3">
        <AlertTriangle v-if="view.attention" class="mt-0.5 h-5 w-5 shrink-0" :class="status.health === 'FETCH_FAILED' ? 'text-red-600' : 'text-amber-700'" />
        <CheckCircle2 v-else class="mt-0.5 h-5 w-5 shrink-0 text-gray-500" />
        <div class="min-w-0">
          <div class="flex flex-wrap items-center gap-2"><h2 class="text-sm font-semibold text-gray-900">{{ t("dashboard.fx.title") }}</h2><Badge :class="view.badgeClass">{{ t(view.labelKey) }}</Badge></div>
          <p class="mt-1 text-xs leading-5 text-gray-600">{{ t(view.descriptionKey) }}</p>
          <p class="mt-1 text-[11px] text-gray-500">{{ t("dashboard.fx.summary", { provider: status.latest_source?.toUpperCase() ?? t("common.notAvailable"), time: status.source_state.last_success_at == null ? t("common.notAvailable") : formatTimestamp(status.source_state.last_success_at, locale) }) }}</p>
        </div>
      </div>
      <Button variant="outline" size="sm" class="w-full shrink-0 sm:w-auto" @click="emit('openFx')">{{ t("dashboard.fx.action") }}</Button>
    </div>
  </section>
</template>
