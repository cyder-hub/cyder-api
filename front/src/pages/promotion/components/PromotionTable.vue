<script setup lang="ts">
import { Ban, ExternalLink, Pencil, Square } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { PromotionDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { multiplierToDiscountPercent } from "@/utils/promotion";
import {
  formatUtcTimestamp,
} from "../composables/promotionForm";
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
  <div class="hidden overflow-hidden rounded-xl border border-gray-200 bg-white md:block">
    <Table>
      <TableHeader>
        <TableRow class="bg-gray-50/80">
          <TableHead>{{ $t("promotionPage.table.identity") }}</TableHead>
          <TableHead>{{ $t("promotionPage.table.target") }}</TableHead>
          <TableHead>{{ $t("promotionPage.table.discount") }}</TableHead>
          <TableHead>{{ $t("promotionPage.table.interval") }}</TableHead>
          <TableHead>{{ $t("promotionPage.table.phase") }}</TableHead>
          <TableHead class="text-right">{{ $t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="promotion in promotions" :key="promotion.id" class="align-top">
          <TableCell>
            <div class="font-medium text-gray-900">{{ promotion.name }}</div>
            <div class="mt-1 text-xs text-gray-500">
              #{{ promotion.id }} · {{ $t("promotionPage.revisionShort") }} {{ promotion.revision }}
            </div>
          </TableCell>
          <TableCell>
            <button
              type="button"
              class="text-left text-sm font-medium text-gray-800 hover:underline"
              :disabled="!promotion.target_summary.target_exists"
              @click="emit('openTarget', promotion)"
            >
              {{ promotionTargetLabel(promotion) }}
              <ExternalLink v-if="promotion.target_summary.target_exists" class="ml-1 inline h-3 w-3" />
            </button>
            <div class="mt-1 font-mono text-[11px] text-gray-500">
              {{ $t(`promotion.scope.${promotion.target.scope}`) }}
            </div>
          </TableCell>
          <TableCell class="font-mono text-sm tabular-nums">
            {{ multiplierToDiscountPercent(promotion.multiplier) }}%
          </TableCell>
          <TableCell class="min-w-56 text-xs text-gray-600">
            <div>{{ formatUtcTimestamp(promotion.starts_at) }}</div>
            <div>{{ promotion.ends_at === null ? $t("promotionPage.openEnded") : formatUtcTimestamp(promotion.ends_at) }}</div>
            <div class="mt-1 text-gray-400">
              {{ $t("promotionPage.localTime") }}: {{ formatTimestamp(promotion.starts_at) }}
            </div>
          </TableCell>
          <TableCell><PromotionPhaseBadge :phase="promotion.phase" /></TableCell>
          <TableCell>
            <div class="flex justify-end gap-1">
              <Button
                v-if="promotion.capabilities.can_update"
                variant="ghost"
                size="icon-sm"
                :aria-label="$t('promotionPage.actions.editNamed', { name: promotion.name })"
                :disabled="busyId === promotion.id"
                @click="emit('edit', promotion)"
              >
                <Pencil class="h-4 w-4" />
              </Button>
              <Button
                v-if="promotion.capabilities.can_cancel"
                variant="ghost"
                size="icon-sm"
                class="text-gray-500"
                :aria-label="$t('promotionPage.actions.cancelNamed', { name: promotion.name })"
                :disabled="busyId === promotion.id"
                @click="emit('cancel', promotion)"
              >
                <Ban class="h-4 w-4" />
              </Button>
              <Button
                v-if="promotion.capabilities.can_terminate"
                variant="ghost"
                size="icon-sm"
                class="text-red-600"
                :aria-label="$t('promotionPage.actions.terminateNamed', { name: promotion.name })"
                :disabled="busyId === promotion.id"
                @click="emit('terminate', promotion)"
              >
                <Square class="h-4 w-4" />
              </Button>
              <span
                v-if="!promotion.capabilities.can_update && !promotion.capabilities.can_cancel && !promotion.capabilities.can_terminate"
                class="text-xs text-gray-400"
              >
                {{ $t("promotionPage.actions.none") }}
              </span>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
