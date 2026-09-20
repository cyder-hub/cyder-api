<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RateCardDetail } from "@/services/types";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";
defineProps<{ cards: RateCardDetail[] }>();
const emit = defineEmits<{ open: [id: number] }>();
</script>
<template>
  <div class="space-y-3">
    <article
      v-for="card in cards"
      :key="card.id"
      class="rounded-xl border border-gray-200 bg-white p-4"
    >
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0">
          <p class="truncate font-medium text-gray-900">{{ card.name }}</p>
          <div class="mt-2 flex flex-wrap gap-1.5">
            <Badge variant="outline">{{
              $t(`modelCapabilities.items.${card.scene}.label`)
            }}</Badge
            ><Badge variant="outline">{{ card.currency_code }}</Badge
            ><Badge v-if="card.archived_at" variant="outline">{{
              $t("rateCardPage.status.archived")
            }}</Badge>
          </div>
        </div>
        <Button size="sm" variant="outline" @click="emit('open', card.id)">{{
          $t("common.open")
        }}</Button>
      </div>
      <p class="mt-3 text-xs text-gray-500">
        {{ $t("rateCardV2.versionCount", { count: card.versions.length }) }} ·
        {{
          buildRateCardLifecycleCapabilities(card).currentVersion
            ? $t("rateCardPage.status.current")
            : $t("rateCardEditPage.timeline.noCurrent")
        }}
      </p>
    </article>
  </div>
</template>
