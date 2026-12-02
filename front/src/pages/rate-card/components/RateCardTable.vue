<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { RateCardDetail } from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";

defineProps<{ cards: RateCardDetail[] }>();
const emit = defineEmits<{ open: [id: number] }>();
const { t } = useI18n();

function lifecycle(card: RateCardDetail) {
  return buildRateCardLifecycleCapabilities(card);
}

function effectiveFrom(card: RateCardDetail): string {
  const capabilities = lifecycle(card);
  const version =
    capabilities.currentVersion ?? capabilities.futureVersions.at(0) ?? null;
  return version
    ? formatTimestamp(version.effective_from)
    : t("rateCardEditPage.timeline.notScheduled");
}
</script>
<template>
  <div
    class="app-table-region overflow-hidden rounded-xl border border-gray-200/80 bg-white"
  >
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("rateCardPage.table.identity") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("rateCard.scene") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("rateCardNewPage.currency") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("rateCardPage.table.current") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("rateCardPage.table.effectiveFrom") }}</TableHead>
          <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow
          v-for="card in cards"
          :key="card.id"
          class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
        >
          <TableCell class="max-w-72">
            <Button
              variant="link"
              class="h-auto max-w-full truncate p-0 text-left font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
              @click="emit('open', card.id)"
            >
              {{ card.name }}
            </Button>
            <p class="mt-0.5 max-w-64 truncate text-xs text-gray-500">
              {{ card.description || $t("rateCardEditPage.noDescription") }}
            </p>
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
              {{ $t(`modelCapabilities.items.${card.scene}.label`) }}
            </Badge>
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="border-gray-200/80 font-mono text-xs font-medium text-gray-700">
              {{ card.currency_code }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap items-center gap-1.5">
              <Badge
                :class="
                  lifecycle(card).currentVersion
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="gap-1.5 font-medium"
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
              <Badge
                v-if="lifecycle(card).futureVersions.length"
                variant="outline"
                class="border-amber-200 bg-amber-50/80 text-[11px] font-medium text-amber-800"
              >
                {{ $t("rateCardPage.status.future") }} ({{ lifecycle(card).futureVersions.length }})
              </Badge>
            </div>
          </TableCell>
          <TableCell class="whitespace-nowrap font-mono text-xs text-gray-600">
            {{ effectiveFrom(card) }}
          </TableCell>
          <TableCell class="text-right">
            <Button
              size="sm"
              variant="ghost"
              class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
              @click="emit('open', card.id)"
            >
              {{ $t("common.open") }}
            </Button>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
