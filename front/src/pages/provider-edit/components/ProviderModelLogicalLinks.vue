<script setup lang="ts">
import { computed } from "vue";
import { Boxes, ExternalLink, Loader2 } from "lucide-vue-next";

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
  <section
    class="rounded-md border border-gray-100 bg-gray-50/70 px-3 py-2.5"
    :data-provider-model-logical-id="modelId"
  >
    <div class="flex items-center gap-1.5 text-xs font-medium text-gray-600">
      <Boxes class="h-3.5 w-3.5" />
      {{ t("providerEditPage.linkedLogical.title") }}
    </div>
    <div v-if="linked.length" class="mt-2 flex flex-wrap gap-1.5">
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
    <p v-else-if="loading" class="mt-2 flex items-center gap-1.5 text-xs text-gray-500">
      <Loader2 class="h-3.5 w-3.5 animate-spin" />
      {{ t("providerEditPage.linkedLogical.loading") }}
    </p>
    <p v-else-if="error" class="mt-2 text-xs leading-5 text-amber-700">
      {{ t("providerEditPage.linkedLogical.loadFailed") }}
    </p>
    <p v-else class="mt-2 text-xs text-gray-500">
      {{ t("providerEditPage.linkedLogical.empty") }}
    </p>
  </section>
</template>
