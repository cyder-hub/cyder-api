<script setup lang="ts">
import { BadgeDollarSign, ChevronRight } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Button } from "@/components/ui/button";
import type { RateCardSummary, RateCardVersionSummary } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import RateCardStatusBadges from "./RateCardStatusBadges.vue";

defineProps<{ cards: RateCardSummary[] }>();
const emit = defineEmits<{
  open: [id: number];
  cost: [card: RateCardSummary];
}>();

function versionLabel(version: RateCardVersionSummary | null): string {
  if (!version) return "—";
  return version.effective_from
    ? `v${version.version_number} · ${formatTimestamp(version.effective_from)}`
    : `v${version.version_number}`;
}
</script>

<template>
  <div class="space-y-3">
    <MobileCrudCard
      v-for="card in cards"
      :key="card.id"
      :title="card.name"
      :description="`${card.model_kind} · ${card.currency_code} · #${card.id}`"
    >
      <template #header>
        <span class="text-xs tabular-nums text-gray-500">
          {{ $t("rateCardPage.bindingCount", { count: card.binding_count }) }}
        </span>
      </template>
      <RateCardStatusBadges :card="card" />
      <dl class="grid grid-cols-1 gap-2 text-xs sm:grid-cols-2">
        <div class="rounded-lg bg-gray-50 px-3 py-2">
          <dt class="text-gray-500">{{ $t("rateCardPage.table.current") }}</dt>
          <dd class="mt-1 font-medium text-gray-800">{{ versionLabel(card.current_version) }}</dd>
        </div>
        <div class="rounded-lg bg-gray-50 px-3 py-2">
          <dt class="text-gray-500">{{ $t("rateCardPage.table.next") }}</dt>
          <dd class="mt-1 font-medium text-gray-800">{{ versionLabel(card.next_future_version) }}</dd>
        </div>
      </dl>
      <template #actions>
        <Button variant="outline" class="w-full justify-center" @click="emit('cost', card)">
          <BadgeDollarSign class="h-4 w-4" />
          {{ $t("rateCardPage.actions.viewMatchingCosts") }}
        </Button>
        <Button variant="outline" class="w-full justify-between" @click="emit('open', card.id)">
          {{ $t("rateCardPage.actions.manage") }}
          <ChevronRight class="h-4 w-4" />
        </Button>
      </template>
    </MobileCrudCard>
  </div>
</template>
