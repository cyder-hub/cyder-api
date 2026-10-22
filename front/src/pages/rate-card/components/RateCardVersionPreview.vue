<script setup lang="ts">
import { computed } from "vue";
import { Badge } from "@/components/ui/badge";
import type { PricingPayloadV5, RateCardVersionDetail } from "@/services/types";
import RateCardPriceMatrix from "./RateCardPriceMatrix.vue";

const props = defineProps<{
  version?: RateCardVersionDetail;
  pricing?: PricingPayloadV5;
  scheduleId?: number | null;
  currency: string;
}>();
const payload = computed(() => props.pricing ?? props.version?.pricing ?? null);
</script>

<template>
  <section
    v-if="payload"
    class="space-y-4 rounded-xl border border-gray-200 bg-white p-4"
    data-rate-card-version-preview
  >
    <div class="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center">
      <Badge variant="outline">{{ currency }}</Badge
      ><Badge v-if="version" variant="outline">{{ new Date(version.effective_from).toLocaleString() }}</Badge
      ><span class="text-xs text-gray-500">{{
        $t("rateCardV2.previewExact")
      }}</span>
    </div>
    <RateCardPriceMatrix :pricing="payload" :schedule-id="scheduleId ?? version?.schedule_id" :currency="currency" />
  </section>
</template>
