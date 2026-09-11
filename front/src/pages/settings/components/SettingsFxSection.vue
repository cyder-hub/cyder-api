<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import FxRatePage from "@/pages/fx-rate/FxRatePage.vue";
import { useFxRateData } from "@/pages/fx-rate/composables/useFxRateData";
import { formatTimestamp } from "@/utils/datetime";

const { t, locale } = useI18n();
const open = ref(false);
const state = useFxRateData();

const observedAt = computed(() => {
  const value = state.latestFact.value?.observed_at;
  return value
    ? formatTimestamp(value, locale.value)
    : t("common.notAvailable");
});

onMounted(() => void state.loadAll());
</script>

<template>
  <section id="fx-rate" class="flex scroll-mt-6 flex-col gap-4">
    <h2 class="text-base font-semibold text-foreground">{{ t("fxRatePage.title") }}</h2>
    <div class="flex flex-col gap-3 border-y border-border py-4 sm:flex-row sm:items-center sm:justify-between">
      <dl>
        <dt class="text-xs text-muted-foreground">{{ t("settingsPage.fx.lastObserved") }}</dt>
        <dd class="mt-1 text-sm font-medium text-foreground">{{ observedAt }}</dd>
      </dl>
      <Button variant="outline" @click="open = true">
        {{ t("common.view") }}
      </Button>
    </div>

    <Dialog v-model:open="open">
      <DialogContent class="max-h-[92dvh] max-w-[min(96rem,calc(100vw-1rem))] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>{{ t("fxRatePage.title") }}</DialogTitle>
          <DialogDescription class="sr-only">{{ t("fxRatePage.description") }}</DialogDescription>
        </DialogHeader>
        <FxRatePage v-if="open" embedded />
      </DialogContent>
    </Dialog>
  </section>
</template>
