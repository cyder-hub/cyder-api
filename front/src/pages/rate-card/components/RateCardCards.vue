<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";

defineProps<{ cards: RateCardDetail[] }>();
const emit = defineEmits<{ open: [id: number] }>();

function lifecycle(card: RateCardDetail) {
  return buildRateCardLifecycleCapabilities(card);
}
</script>
<template>
  <div class="grid grid-cols-1 gap-3">
    <article
      v-for="card in cards"
      :key="card.id"
      class="rounded-xl border border-gray-200/80 bg-white p-4"
    >
      <div class="flex items-start justify-between gap-3">
        <div class="min-w-0">
          <Button
            variant="link"
            class="h-auto max-w-full truncate p-0 text-left font-semibold text-gray-900 sm:h-auto"
            @click="emit('open', card.id)"
          >
            {{ card.name }}
          </Button>
          <p v-if="card.description" class="mt-0.5 line-clamp-2 text-xs text-gray-500">
            {{ card.description }}
          </p>
        </div>
        <Badge
          :class="
            lifecycle(card).currentVersion
              ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
              : 'border-gray-200 bg-gray-100 text-gray-500'
          "
          class="shrink-0 gap-1.5 font-medium"
        >
          <span
            class="h-1.5 w-1.5 shrink-0 rounded-full"
            :class="lifecycle(card).currentVersion ? 'bg-emerald-500' : 'bg-gray-400'"
          />
          {{
            lifecycle(card).currentVersion
              ? $t("rateCardPage.status.current")
              : $t("rateCardEditPage.timeline.noCurrent")
          }}
        </Badge>
      </div>

      <div class="mt-3 flex flex-wrap items-center gap-1.5">
        <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 text-xs font-medium text-gray-700">
          {{ $t(`modelCapabilities.items.${card.scene}.label`) }}
        </Badge>
        <Badge variant="outline" class="border-gray-200/80 font-mono text-xs text-gray-700">
          {{ card.currency_code }}
        </Badge>
        <Badge
          v-if="lifecycle(card).futureVersions.length"
          variant="outline"
          class="border-amber-200 bg-amber-50/80 text-[11px] font-medium text-amber-800"
        >
          {{ $t("rateCardPage.status.future") }} ({{ lifecycle(card).futureVersions.length }})
        </Badge>
      </div>

      <div class="mt-3 flex items-center justify-between gap-3 border-t border-gray-100 pt-3">
        <div class="min-w-0 space-y-0.5 text-xs text-gray-500">
          <p class="font-medium text-gray-600">{{ $t("rateCard.versionCount", { count: card.versions.length }) }}</p>
          <p v-if="lifecycle(card).currentVersion" class="font-mono text-[11px] text-gray-500">
            {{ formatTimestamp(lifecycle(card).currentVersion!.effective_from) }}
          </p>
        </div>
        <Button size="sm" variant="outline" class="shrink-0" @click="emit('open', card.id)">
          {{ $t("common.open") }}
        </Button>
      </div>
    </article>
  </div>
</template>
