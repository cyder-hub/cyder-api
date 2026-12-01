<script setup lang="ts">
import { computed } from "vue";
import { Badge } from "@/components/ui/badge";
import type { PricingPayload, RateCardVersionDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import RateCardPriceMatrix from "./RateCardPriceMatrix.vue";

const props = defineProps<{
  version?: RateCardVersionDetail;
  pricing?: PricingPayload;
  scheduleId?: number | null;
  currency: string;
}>();
const payload = computed(() => props.pricing ?? props.version?.pricing ?? null);
</script>

<template>
  <section
    v-if="payload"
    class="space-y-3"
    data-rate-card-version-preview
  >
    <div class="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center">
      <Badge variant="outline" class="w-fit border-gray-200/80 font-mono text-xs text-gray-700">{{ currency }}</Badge>
      <Badge v-if="version" variant="outline" class="w-fit border-gray-200/80 bg-gray-50/80 font-mono text-xs text-gray-700">
        {{ formatTimestamp(version.effective_from) }}
      </Badge>
      <span class="text-xs text-gray-500">{{
        $t("rateCard.previewExact")
      }}</span>
    </div>
    <RateCardPriceMatrix :pricing="payload" :schedule-id="scheduleId ?? version?.schedule_id" :currency="currency" />
  </section>
</template>
