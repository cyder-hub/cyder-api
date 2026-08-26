<template>
  <div
    class="flex min-w-0 flex-wrap items-center gap-1.5"
    role="status"
    :aria-label="t('modelBilling.statusAria', { mode: t(`modelBilling.mode.${billingMode}`), readiness: t(view.labelKey) })"
  >
    <Badge variant="outline" class="font-mono text-[11px]">
      {{ t(`modelBilling.mode.${billingMode}`) }}
    </Badge>
    <Badge variant="outline" class="text-[11px]" :class="view.className">
      {{ t(view.labelKey) }}
    </Badge>
    <p v-if="showDescription" class="basis-full text-xs leading-5 text-gray-500">
      {{ t(view.descriptionKey) }}
    </p>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import type {
  BillingMode,
  ModelBillingReadiness,
} from "@/services/types";
import { buildModelBillingReadinessView } from "../composables/modelBillingViewModel";

const props = withDefaults(
  defineProps<{
    billingMode: BillingMode;
    readiness: ModelBillingReadiness;
    showDescription?: boolean;
  }>(),
  { showDescription: false },
);

const { t } = useI18n();
const view = computed(() => buildModelBillingReadinessView(props.readiness));
</script>
