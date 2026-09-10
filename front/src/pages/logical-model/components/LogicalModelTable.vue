<script setup lang="ts">
import { Activity, BadgeDollarSign, Pencil, Repeat2, ScrollText, Signature, Trash2 } from "lucide-vue-next";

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
import type { LogicalModelDetail } from "@/services/types";
import {
  buildLogicalCostLocation,
  buildLogicalRecordLocation,
} from "../composables/logicalOperationsLinks";

defineProps<{
  items: LogicalModelDetail[];
  busyId: number | null;
}>();

defineEmits<{
  availability: [id: number];
  edit: [id: number];
  rename: [item: LogicalModelDetail];
  switch: [item: LogicalModelDetail];
  delete: [item: LogicalModelDetail];
}>();
</script>

<template>
  <div class="overflow-hidden rounded-xl border border-gray-200 bg-white">
    <Table>
      <TableHeader>
        <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("logicalModelPage.table.logical") }}
          </TableHead>
          <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("logicalModelPage.table.target") }}
          </TableHead>
          <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("logicalModelPage.table.kind") }}
          </TableHead>
          <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("logicalModelPage.table.status") }}
          </TableHead>
          <TableHead class="text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("logicalModelPage.table.revision") }}
          </TableHead>
          <TableHead class="text-right text-xs font-medium uppercase tracking-wider text-gray-500">
            {{ $t("common.actions") }}
          </TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="item in items" :key="item.logical_model.id">
          <TableCell>
            <div class="min-w-0">
              <p class="font-mono text-sm font-medium text-gray-900">
                {{ item.logical_model.public_name }}
              </p>
              <p class="mt-1 max-w-sm truncate text-xs text-gray-500">
                {{ item.logical_model.description || $t("logicalModelPage.noDescription") }}
              </p>
            </div>
          </TableCell>
          <TableCell>
            <p class="font-mono text-sm text-gray-800">{{ item.target.public_name }}</p>
            <p class="mt-1 text-xs text-gray-500">
              {{ item.target.provider.name }} · {{ item.target.provider.provider_key }} · #{{ item.target.id }}
            </p>
          </TableCell>
          <TableCell>
            <Badge variant="outline" class="font-mono text-[11px]">
              {{ $t(`modelKinds.${item.logical_model.model_kind}`) }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap gap-1.5">
              <Badge :variant="item.logical_model.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[11px]">
                {{ item.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
              </Badge>
              <Badge
                v-if="!item.target.is_enabled || !item.target.provider.is_enabled"
                variant="outline"
                class="font-mono text-[11px] text-gray-600"
              >
                {{ $t("logicalModelPage.targetInactive") }}
              </Badge>
            </div>
          </TableCell>
          <TableCell class="font-mono text-xs text-gray-600">
            v{{ item.logical_model.revision }}
          </TableCell>
          <TableCell class="text-right">
            <div class="flex justify-end gap-1">
              <Button variant="ghost" size="icon-sm" :aria-label="$t('logicalModelPage.availability.action')" :disabled="busyId === item.logical_model.id" @click="$emit('availability', item.logical_model.id)">
                <Activity class="h-3.5 w-3.5" />
              </Button>
              <Button as-child variant="ghost" size="icon-sm">
                <RouterLink :to="buildLogicalRecordLocation(item.logical_model.id)" :aria-label="$t('logicalModelPage.actions.viewRecords')">
                  <ScrollText class="h-3.5 w-3.5" />
                </RouterLink>
              </Button>
              <Button as-child variant="ghost" size="icon-sm">
                <RouterLink :to="buildLogicalCostLocation(item.logical_model.id)" :aria-label="$t('logicalModelPage.actions.viewCosts')">
                  <BadgeDollarSign class="h-3.5 w-3.5" />
                </RouterLink>
              </Button>
              <Button variant="ghost" size="sm" :disabled="busyId === item.logical_model.id" @click="$emit('switch', item)">
                <Repeat2 class="mr-1.5 h-3.5 w-3.5" />
                {{ $t("lifecycle.switch.action") }}
              </Button>
              <Button variant="ghost" size="sm" :disabled="busyId === item.logical_model.id" @click="$emit('edit', item.logical_model.id)">
                <Pencil class="mr-1.5 h-3.5 w-3.5" />
                {{ $t("common.edit") }}
              </Button>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('logicalModelPage.rename.action')" :disabled="busyId === item.logical_model.id" @click="$emit('rename', item)">
                <Signature class="h-3.5 w-3.5" />
              </Button>
              <Button variant="ghost" size="sm" class="text-gray-400 hover:text-red-600" :disabled="busyId === item.logical_model.id" @click="$emit('delete', item)">
                <Trash2 class="h-3.5 w-3.5" />
                <span class="sr-only">{{ $t("common.delete") }}</span>
              </Button>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
