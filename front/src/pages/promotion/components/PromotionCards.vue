<script setup lang="ts">
import { Ban, ExternalLink, Pencil, Square } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Button } from "@/components/ui/button";
import type { PromotionDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { multiplierToDiscountPercent } from "@/utils/promotion";
import { formatUtcTimestamp } from "../composables/promotionForm";
import { promotionTargetLabel } from "../composables/promotionPresentation";
import PromotionPhaseBadge from "./PromotionPhaseBadge.vue";

defineProps<{ promotions: PromotionDetail[]; busyId: number | null }>();
const emit = defineEmits<{
  edit: [promotion: PromotionDetail];
  cancel: [promotion: PromotionDetail];
  terminate: [promotion: PromotionDetail];
  openTarget: [promotion: PromotionDetail];
}>();
</script>

<template>
  <div class="space-y-3 md:hidden">
    <MobileCrudCard
      v-for="promotion in promotions"
      :key="promotion.id"
      :title="promotion.name"
      :description="`#${promotion.id} · ${$t('promotionPage.revisionShort')} ${promotion.revision}`"
    >
      <template #header>
        <PromotionPhaseBadge :phase="promotion.phase" />
      </template>
      <dl class="space-y-2 text-xs">
        <div class="rounded-lg border border-gray-100 px-3 py-2.5">
          <dt class="text-gray-500">{{ $t("promotionPage.table.target") }}</dt>
          <dd class="mt-1 flex items-center justify-between gap-3 font-medium text-gray-800">
            <span>{{ promotionTargetLabel(promotion) }}</span>
            <Button
              v-if="promotion.target_summary.target_exists"
              variant="ghost"
              size="icon-sm"
              :aria-label="$t('promotionPage.actions.openTarget', { target: promotionTargetLabel(promotion) })"
              @click="emit('openTarget', promotion)"
            >
              <ExternalLink class="h-4 w-4" />
            </Button>
          </dd>
        </div>
        <div class="grid grid-cols-2 gap-2">
          <div class="rounded-lg bg-gray-50 px-3 py-2.5">
            <dt class="text-gray-500">{{ $t("promotionPage.table.discount") }}</dt>
            <dd class="mt-1 font-mono text-sm font-semibold text-gray-900">
              {{ multiplierToDiscountPercent(promotion.multiplier) }}%
            </dd>
          </div>
          <div class="rounded-lg bg-gray-50 px-3 py-2.5">
            <dt class="text-gray-500">{{ $t("promotionPage.scope") }}</dt>
            <dd class="mt-1 font-mono text-gray-800">{{ $t(`promotion.scope.${promotion.target.scope}`) }}</dd>
          </div>
        </div>
        <div class="rounded-lg border border-gray-100 px-3 py-2.5 text-gray-600">
          <dt class="text-gray-500">{{ $t("promotionPage.table.interval") }}</dt>
          <dd class="mt-1">{{ formatUtcTimestamp(promotion.starts_at) }}</dd>
          <dd>{{ promotion.ends_at === null ? $t("promotionPage.openEnded") : formatUtcTimestamp(promotion.ends_at) }}</dd>
          <dd class="mt-1 text-gray-400">
            {{ $t("promotionPage.localTime") }}: {{ formatTimestamp(promotion.starts_at) }}
          </dd>
        </div>
      </dl>
      <template #actions>
        <Button
          v-if="promotion.capabilities.can_update"
          variant="outline"
          size="sm"
          class="w-full"
          :disabled="busyId === promotion.id"
          @click="emit('edit', promotion)"
        >
          <Pencil class="h-4 w-4" />
          {{ $t("common.edit") }}
        </Button>
        <Button
          v-if="promotion.capabilities.can_cancel"
          variant="outline"
          size="sm"
          class="w-full"
          :disabled="busyId === promotion.id"
          @click="emit('cancel', promotion)"
        >
          <Ban class="h-4 w-4" />
          {{ $t("promotionPage.actions.cancel") }}
        </Button>
        <Button
          v-if="promotion.capabilities.can_terminate"
          variant="outline"
          size="sm"
          class="w-full border-red-200 text-red-700"
          :disabled="busyId === promotion.id"
          @click="emit('terminate', promotion)"
        >
          <Square class="h-4 w-4" />
          {{ $t("promotionPage.actions.terminate") }}
        </Button>
        <span
          v-if="!promotion.capabilities.can_update && !promotion.capabilities.can_cancel && !promotion.capabilities.can_terminate"
          class="w-full py-2 text-center text-xs text-gray-400"
        >
          {{ $t("promotionPage.actions.none") }}
        </span>
      </template>
    </MobileCrudCard>
  </div>
</template>
