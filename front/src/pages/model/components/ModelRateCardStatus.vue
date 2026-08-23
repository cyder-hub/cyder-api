<script setup lang="ts">
import { computed } from "vue";

import { Badge } from "@/components/ui/badge";
import type { ModelRateCardSummary } from "@/services/types";
import { modelRateCardDisplayState } from "../composables/modelRateCardViewModel";

const props = defineProps<{ rateCard: ModelRateCardSummary | null }>();
const state = computed(() => modelRateCardDisplayState(props.rateCard));
</script>

<template>
  <div class="flex max-w-sm flex-wrap items-center gap-1.5">
    <Badge
      :variant="state === 'CURRENT' ? 'secondary' : 'outline'"
      :class="state === 'ARCHIVED_BOUND' || state === 'NO_EFFECTIVE_VERSION' ? 'border-amber-300 bg-amber-50 text-amber-800' : ''"
    >
      {{ $t(`modelRateCard.state.${state}`) }}
    </Badge>
    <template v-if="rateCard">
      <span class="max-w-40 truncate text-xs font-medium text-gray-700">{{ rateCard.name }}</span>
      <span class="font-mono text-[11px] text-gray-500">{{ rateCard.currency_code }}</span>
      <span v-if="rateCard.current_version" class="font-mono text-[11px] text-gray-500">v{{ rateCard.current_version.version_number }}</span>
      <span v-if="rateCard.next_future_version" class="font-mono text-[11px] text-gray-500">{{ $t("modelRateCard.next", { version: rateCard.next_future_version.version_number }) }}</span>
    </template>
  </div>
</template>
