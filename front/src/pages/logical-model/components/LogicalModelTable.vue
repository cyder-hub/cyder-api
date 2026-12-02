<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { LogicalModelDetail, ModelSummaryItem } from "@/services/types";

const props = defineProps<{
  items: LogicalModelDetail[];
  models: ModelSummaryItem[];
  busyId: number | null;
}>();
defineEmits<{ availability: [id: number]; edit: [id: number] }>();
const target = (id: number) => props.models.find((model) => model.id === id);
</script>

<template>
  <div class="app-table-region overflow-hidden rounded-xl border border-gray-200/80 bg-white">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("logicalModelPage.table.logical") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("logicalModelPage.table.target") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("logicalModelPage.policy.label") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("modelPage.table.capabilities") }}</TableHead>
          <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("logicalModelPage.table.status") }}</TableHead>
          <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow
          v-for="item in items"
          :key="item.id"
          class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
        >
          <TableCell class="max-w-64">
            <Button
              variant="link"
              class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
              :disabled="busyId === item.id"
              @click="$emit('edit', item.id)"
            >
              {{ item.public_name }}
            </Button>
            <p v-if="item.description" class="mt-0.5 max-w-64 truncate text-xs text-gray-500">{{ item.description }}</p>
          </TableCell>
          <TableCell>
            <template v-if="target(item.target_model_id)">
              <p class="text-sm font-medium text-gray-900">{{ target(item.target_model_id)?.provider_name }}</p>
              <p class="font-mono text-xs text-gray-500">{{ target(item.target_model_id)?.public_name }}</p>
            </template>
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-medium text-gray-700">
              {{ $t(`logicalModelPage.policy.${item.capability_policy.mode}`) }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex max-w-sm flex-wrap gap-1">
              <Badge v-for="capability in item.effective_capabilities" :key="capability" variant="secondary" class="bg-gray-100 text-[11px] font-normal text-gray-700">
                {{ $t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <Badge
              :class="item.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
              class="gap-1.5 font-medium"
            >
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :class="item.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
              />
              {{ item.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex justify-end gap-1">
              <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-600 hover:text-gray-950" :disabled="busyId === item.id" @click="$emit('availability', item.id)">
                {{ $t("logicalModelPage.availability.action") }}
              </Button>
              <Button variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950" :disabled="busyId === item.id" @click="$emit('edit', item.id)">
                {{ $t("common.edit") }}
              </Button>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
