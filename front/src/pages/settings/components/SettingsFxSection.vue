<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute } from "vue-router";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import FxRatePage from "@/pages/fx-rate/FxRatePage.vue";
import { fxAvailability } from "@/pages/fx-rate/composables/fxRateState";
import { useFxRateData } from "@/pages/fx-rate/composables/useFxRateData";
import { formatTimestamp } from "@/utils/datetime";

const { t, locale } = useI18n();
const route = useRoute();
const open = ref(false);
const state = useFxRateData();

const availability = computed(() => state.status.value ? fxAvailability(state.status.value) : null);
const effectiveAt = computed(() => {
  const value = state.latestFact.value?.effective_at;
  return value != null
    ? formatTimestamp(value, locale.value)
    : t("common.notAvailable");
});

onMounted(() => void state.loadAll());
watch(open, (value) => { if (!value) void state.loadAll(); });
watch(
  () => route.query.fact_id,
  (value) => {
    if (typeof value === "string" && /^[1-9]\d*$/.test(value)) open.value = true;
  },
  { immediate: true },
);
</script>

<template>
  <section id="fx-rate" class="flex scroll-mt-6 flex-col gap-3.5 rounded-xl border border-gray-200/80 bg-white p-5 sm:p-6">
    <div class="flex flex-wrap items-center justify-between gap-3">
      <h2 class="text-sm font-semibold text-gray-900">{{ t("fxRatePage.title") }}</h2>
      <Button variant="outline" size="sm" @click="open = true">
        {{ t("common.view") }}
      </Button>
    </div>
    <div class="flex flex-col gap-2 border-t border-gray-100 pt-3.5 sm:flex-row sm:items-center sm:justify-between">
      <dl>
        <dt class="text-xs text-gray-500">{{ t("settingsPage.fx.currentEffective") }}</dt>
        <dd class="mt-0.5 font-mono text-sm font-medium text-gray-900">{{ effectiveAt }}</dd>
      </dl>
    </div>

    <p
      v-if="availability"
      class="rounded-lg border px-3 py-2 text-xs"
      :class="availability.blocked ? 'border-red-200 bg-red-50 font-medium text-red-700' : 'border-gray-200/80 bg-gray-50/70 text-gray-600'"
      :role="availability.blocked ? 'alert' : 'status'"
    >
      {{ t(availability.descriptionKey) }}
    </p>

    <Dialog v-model:open="open">
      <DialogContent class="flex h-[min(92dvh,calc(100dvh-1rem))] max-h-[92dvh] max-w-[calc(100vw-1rem)] flex-col gap-0 overflow-hidden p-0 sm:h-[min(90dvh,48rem)] sm:max-w-[min(96rem,calc(100vw-2rem))]">
        <DialogHeader class="shrink-0 border-b border-gray-100 px-6 py-4">
          <DialogTitle>{{ t("fxRatePage.title") }}</DialogTitle>
          <DialogDescription class="sr-only">{{ t("fxRatePage.description") }}</DialogDescription>
        </DialogHeader>
        <div class="min-h-0 flex-1 overflow-y-auto px-6 py-4">
          <FxRatePage v-if="open" embedded />
        </div>
      </DialogContent>
    </Dialog>
  </section>
</template>
