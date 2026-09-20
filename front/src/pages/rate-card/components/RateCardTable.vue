<script setup lang="ts">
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
import { buildRateCardLifecycleCapabilities } from "../composables/rateCardEditState";
defineProps<{ cards: RateCardDetail[] }>();
const emit = defineEmits<{ open: [id: number] }>();
</script>
<template>
  <div
    class="app-table-region overflow-hidden rounded-xl border border-gray-200 bg-white"
  >
    <Table scroll class="min-w-[760px]"
      ><TableHeader sticky
        ><TableRow
          ><TableHead>{{ $t("rateCardPage.table.identity") }}</TableHead
          ><TableHead>{{ $t("rateCardV2.scene") }}</TableHead
          ><TableHead>{{ $t("rateCardNewPage.currency") }}</TableHead
          ><TableHead>{{ $t("rateCardPage.table.current") }}</TableHead
          ><TableHead>{{ $t("rateCardV2.versions") }}</TableHead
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
              ? `v${buildRateCardLifecycleCapabilities(card).currentVersion?.version_no}`
              : $t("rateCardEditPage.timeline.noCurrent")
          }}</TableCell
          ><TableCell>{{ card.versions.length }}</TableCell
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
