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
  <div class="app-table-region overflow-hidden rounded-lg border border-gray-200 bg-white">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead>{{ $t("logicalModelPage.table.logical") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.table.target") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.policy.label") }}</TableHead>
          <TableHead>{{ $t("modelPage.table.capabilities") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.table.status") }}</TableHead>
          <TableHead class="text-right">{{ $t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="item in items" :key="item.id">
          <TableCell>
            <p class="font-mono text-sm font-medium">{{ item.public_name }}</p>
            <p v-if="item.description" class="mt-1 max-w-64 truncate text-xs text-gray-500">{{ item.description }}</p>
          </TableCell>
          <TableCell>
            <template v-if="target(item.target_model_id)">
              <p class="text-sm text-gray-900">{{ target(item.target_model_id)?.provider_name }}</p>
              <p class="font-mono text-xs text-gray-500">{{ target(item.target_model_id)?.public_name }}</p>
            </template>
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="text-[11px]">
              {{ $t(`logicalModelPage.policy.${item.capability_policy.mode}`) }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex max-w-sm flex-wrap gap-1.5">
              <Badge v-for="capability in item.effective_capabilities" :key="capability" variant="secondary" class="text-[11px]">
                {{ $t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <Badge :variant="item.is_enabled ? 'secondary' : 'outline'">
              {{ item.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex justify-end gap-1">
              <Button variant="ghost" size="sm" :disabled="busyId === item.id" @click="$emit('availability', item.id)">
                {{ $t("logicalModelPage.availability.action") }}
              </Button>
              <Button variant="ghost" size="sm" :disabled="busyId === item.id" @click="$emit('edit', item.id)">
                {{ $t("common.edit") }}
              </Button>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
