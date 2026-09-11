<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { getRateCard } from "@/services/rateCards";
import type { RateCardDetail, RateCardVersionDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { normalizeError } from "@/utils/error";
import RateCardVersionPreview from "./RateCardVersionPreview.vue";

const props = defineProps<{
  rateCardId: number;
  rateCardName: string;
}>();

const { t } = useI18n();
const open = ref(false);
const detail = ref<RateCardDetail | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);
let controller: AbortController | null = null;
let sequence = 0;

const latestVersion = computed<RateCardVersionDetail | null>(() => {
  const versions = [...(detail.value?.versions ?? [])]
    .sort((left, right) => right.version_no - left.version_no);
  return versions.find((version) => version.phase !== "CANCELLED") ?? versions[0] ?? null;
});

async function load(force = false): Promise<void> {
  if (!open.value || (!force && detail.value?.id === props.rateCardId)) return;
  controller?.abort();
  const requestController = new AbortController();
  controller = requestController;
  const requestSequence = ++sequence;
  loading.value = true;
  error.value = null;
  try {
    const result = await getRateCard(props.rateCardId, requestController.signal);
    if (requestSequence === sequence) detail.value = result;
  } catch (cause) {
    if (!requestController.signal.aborted && requestSequence === sequence) {
      error.value = normalizeError(cause, t("common.unknownError")).message;
    }
  } finally {
    if (requestSequence === sequence) loading.value = false;
  }
}

function setOpen(value: boolean): void {
  open.value = value;
  if (value) void load();
  else controller?.abort();
}

watch(() => props.rateCardId, () => {
  controller?.abort();
  sequence += 1;
  detail.value = null;
  error.value = null;
  loading.value = false;
  if (open.value) void load();
});

onBeforeUnmount(() => controller?.abort());
</script>

<template>
  <Popover :open="open" @update:open="setOpen">
    <PopoverTrigger as-child>
      <slot />
    </PopoverTrigger>
    <PopoverContent
      align="end"
      class="w-fit min-w-[min(36rem,calc(100vw-2rem))] max-w-[min(56rem,calc(100vw-2rem))] p-4"
    >
      <div v-if="loading" class="flex min-h-28 items-center justify-center gap-2 text-sm text-muted-foreground">
        <Loader2 class="size-4 animate-spin" />
        {{ t("modelRateCard.preview.loading") }}
      </div>

      <div v-else-if="error" class="flex min-h-28 flex-col items-center justify-center gap-3 text-center">
        <p role="alert" class="text-sm text-destructive">{{ error }}</p>
        <Button variant="outline" size="sm" @click="load(true)">{{ t("common.retry") }}</Button>
      </div>

      <div v-else-if="detail && latestVersion" class="min-w-0 space-y-3">
        <div class="flex flex-wrap items-center gap-2 text-xs">
          <span class="mr-auto max-w-64 truncate font-medium text-foreground">{{ detail.name || rateCardName }}</span>
          <Badge variant="outline">v{{ latestVersion.version_no }}</Badge>
          <Badge variant="outline">{{ t(`rateCardVersion.phase.${latestVersion.phase}`) }}</Badge>
          <span class="text-muted-foreground">{{ formatTimestamp(latestVersion.effective_from) }}</span>
        </div>
        <RateCardVersionPreview :version="latestVersion" :currency="detail.currency_code" />
      </div>

      <p v-else class="py-10 text-center text-sm text-muted-foreground">
        {{ t("modelRateCard.preview.empty") }}
      </p>
    </PopoverContent>
  </Popover>
</template>
