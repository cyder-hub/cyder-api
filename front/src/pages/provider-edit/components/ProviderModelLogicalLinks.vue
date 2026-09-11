<script setup lang="ts">
import { computed } from "vue";
import { ExternalLink } from "lucide-vue-next";

import { useAppI18n } from "@/i18n";
import { buildLogicalAvailabilityLocation } from "@/pages/logical-model/composables/logicalOperationsLinks";
import type { LogicalModelDetail } from "@/services/types";

const props = defineProps<{
  modelId: number;
  logicalModels: LogicalModelDetail[];
  loading: boolean;
  error: string | null;
}>();

const { t } = useAppI18n();
const linked = computed(() =>
  props.logicalModels.filter(
    (item) => item.logical_model.target_model_id === props.modelId,
  ),
);
</script>

<template>
  <div
    v-if="linked.length"
    class="flex flex-wrap gap-1.5"
    :data-provider-model-logical-id="modelId"
  >
    <RouterLink
      v-for="item in linked"
      :key="item.logical_model.id"
      :to="buildLogicalAvailabilityLocation(item.logical_model.id)"
      class="inline-flex min-h-8 items-center gap-1 rounded-md border border-gray-200 bg-white px-2 py-1 font-mono text-xs text-gray-700 outline-none hover:border-gray-400 hover:text-gray-950 focus-visible:ring-2 focus-visible:ring-gray-300"
      :aria-label="t('providerEditPage.linkedLogical.open', { name: item.logical_model.public_name })"
    >
      {{ item.logical_model.public_name }}
      <ExternalLink class="h-3 w-3" />
    </RouterLink>
  </div>
</template>
