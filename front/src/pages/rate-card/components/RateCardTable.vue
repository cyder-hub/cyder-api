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

function effectiveFrom(card: RateCardDetail): string {
  const capabilities = buildRateCardLifecycleCapabilities(card);
  const version =
    capabilities.currentVersion ?? capabilities.futureVersions.at(0) ?? null;
  return version
    ? formatTimestamp(version.effective_from)
    : t("rateCardEditPage.timeline.notScheduled");
}
</script>
<template>
  <div
    class="app-table-region overflow-hidden rounded-xl border border-gray-200 bg-white"
  >
    <Table scroll
      ><TableHeader sticky
        ><TableRow
          ><TableHead>{{ $t("rateCardPage.table.identity") }}</TableHead
          ><TableHead>{{ $t("rateCardV2.scene") }}</TableHead
          ><TableHead>{{ $t("rateCardNewPage.currency") }}</TableHead
          ><TableHead>{{ $t("rateCardPage.table.current") }}</TableHead
          ><TableHead>{{ $t("rateCardPage.table.effectiveFrom") }}</TableHead
          ><TableHead /></TableRow></TableHeader
      ><TableBody
        ><TableRow v-for="card in cards" :key="card.id"
          ><TableCell
            ><p class="font-medium">{{ card.name }}</p>
            <p class="max-w-64 truncate text-xs text-gray-500">
              {{ card.description || $t("rateCardEditPage.noDescription") }}
            </p></TableCell
          ><TableCell
            ><Badge variant="outline">{{
              $t(`modelCapabilities.items.${card.scene}.label`)
            }}</Badge></TableCell
          ><TableCell class="font-mono">{{ card.currency_code }}</TableCell
          ><TableCell>{{
            buildRateCardLifecycleCapabilities(card).currentVersion
              ? new Date(buildRateCardLifecycleCapabilities(card).currentVersion!.effective_from).toLocaleString()
              : $t("rateCardEditPage.timeline.noCurrent")
          }}</TableCell
          ><TableCell
            class="whitespace-nowrap font-mono text-xs text-gray-600"
            >{{ effectiveFrom(card) }}</TableCell
          ><TableCell class="text-right"
            ><Button
              size="sm"
              variant="outline"
              @click="emit('open', card.id)"
              >{{ $t("common.open") }}</Button
            ></TableCell
          ></TableRow
        ></TableBody
      ></Table
    >
  </div>
</template>
