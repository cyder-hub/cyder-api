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
  <section id="fx-rate" class="flex scroll-mt-6 flex-col gap-4">
    <h2 class="text-base font-semibold text-foreground">{{ t("fxRatePage.title") }}</h2>
    <div class="flex flex-col gap-3 border-y border-border py-4 sm:flex-row sm:items-center sm:justify-between">
      <dl>
        <dt class="text-xs text-muted-foreground">{{ t("settingsPage.fx.currentEffective") }}</dt>
        <dd class="mt-1 text-sm font-medium text-foreground">{{ effectiveAt }}</dd>
      </dl>
      <Button variant="outline" @click="open = true">
        {{ t("common.view") }}
      </Button>
    </div>

    <p v-if="availability" class="text-sm" :class="{ 'font-semibold text-destructive': availability.blocked }" :role="availability.blocked ? 'alert' : 'status'">{{ t(availability.descriptionKey) }}</p>

    <Dialog v-model:open="open">
      <DialogContent class="h-[min(92dvh,calc(100dvh-1rem))] max-h-[92dvh] max-w-[calc(100vw-1rem)] overflow-hidden sm:h-[min(90dvh,48rem)] sm:max-w-[min(96rem,calc(100vw-2rem))]">
        <DialogHeader>
          <DialogTitle>{{ t("fxRatePage.title") }}</DialogTitle>
          <DialogDescription class="sr-only">{{ t("fxRatePage.description") }}</DialogDescription>
        </DialogHeader>
        <div class="min-h-0 flex-1 overflow-y-auto pr-1">
          <FxRatePage v-if="open" embedded />
        </div>
      </DialogContent>
    </Dialog>
  </section>
</template>
