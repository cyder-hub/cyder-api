<script setup lang="ts">
import { BadgeDollarSign, ChevronRight } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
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
  const effective = version.effective_from
    ? formatTimestamp(version.effective_from)
    : "—";
  return `v${version.version_number} · ${effective}`;
}
</script>

<template>
  <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
    <Table>
      <TableHeader>
        <TableRow class="bg-gray-50/80">
          <TableHead>{{ $t("rateCardPage.table.identity") }}</TableHead>
          <TableHead>{{ $t("rateCardPage.table.status") }}</TableHead>
          <TableHead>{{ $t("rateCardPage.table.current") }}</TableHead>
          <TableHead>{{ $t("rateCardPage.table.next") }}</TableHead>
          <TableHead class="text-right">{{ $t("rateCardPage.table.bindings") }}</TableHead>
          <TableHead class="w-24"><span class="sr-only">{{ $t("common.actions") }}</span></TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="card in cards" :key="card.id" class="align-top">
          <TableCell>
            <button class="text-left" type="button" @click="emit('open', card.id)">
              <span class="block font-medium text-gray-900 hover:underline">{{ card.name }}</span>
              <span class="mt-1 block text-xs text-gray-500">
                {{ card.model_kind }} · {{ card.currency_code }} · #{{ card.id }}
              </span>
            </button>
          </TableCell>
          <TableCell><RateCardStatusBadges :card="card" /></TableCell>
          <TableCell class="whitespace-nowrap text-xs text-gray-600">
            {{ versionLabel(card.current_version) }}
          </TableCell>
          <TableCell class="whitespace-nowrap text-xs text-gray-600">
            {{ versionLabel(card.next_future_version) }}
          </TableCell>
          <TableCell class="text-right tabular-nums">{{ card.binding_count }}</TableCell>
          <TableCell>
            <div class="flex justify-end gap-1">
              <Button
                variant="ghost"
                size="icon-sm"
                :aria-label="$t('rateCardPage.actions.viewCosts', { name: card.name })"
                @click="emit('cost', card)"
              >
                <BadgeDollarSign class="h-4 w-4" />
              </Button>
              <Button
                variant="ghost"
                size="icon-sm"
                :aria-label="$t('rateCardPage.actions.open', { name: card.name })"
                @click="emit('open', card.id)"
              >
                <ChevronRight class="h-4 w-4" />
              </Button>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
