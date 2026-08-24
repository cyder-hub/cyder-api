<script setup lang="ts">
import { computed } from "vue";

import { Badge } from "@/components/ui/badge";
import type { PromotionPhase } from "@/services/types";

const props = defineProps<{ phase: PromotionPhase }>();

const phaseClass = computed(() => {
  switch (props.phase) {
    case "CURRENT":
      return "border-emerald-200 bg-emerald-50 text-emerald-700";
    case "FUTURE":
      return "border-blue-200 bg-blue-50 text-blue-700";
    case "CANCELLED":
      return "border-gray-300 bg-gray-100 text-gray-600";
    case "HISTORICAL":
      return "border-gray-200 bg-white text-gray-500";
  }
});
</script>

<template>
  <Badge variant="outline" :class="phaseClass">
    {{ $t(`promotion.phase.${phase}`) }}
  </Badge>
</template>
