<script setup lang="ts">
import { MoreHorizontal } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import type { LogicalModelDetail } from "@/services/types";
import { buildLogicalRecordLocation } from "../composables/logicalOperationsLinks";

defineProps<{ items: LogicalModelDetail[]; busyId: number | null }>();
defineEmits<{
  availability: [id: number];
  edit: [id: number];
  rename: [item: LogicalModelDetail];
  switch: [item: LogicalModelDetail];
  delete: [item: LogicalModelDetail];
}>();
</script>

<template>
  <div class="app-table-region overflow-hidden rounded-lg border border-border bg-background">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead>{{ $t("logicalModelPage.table.logical") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.table.target") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.table.kind") }}</TableHead>
          <TableHead>{{ $t("logicalModelPage.table.status") }}</TableHead>
          <TableHead class="text-right">{{ $t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="item in items" :key="item.logical_model.id">
          <TableCell class="font-mono text-sm font-medium">{{ item.logical_model.public_name }}</TableCell>
          <TableCell>
            <div class="flex flex-col gap-1 text-sm">
              <Button as-child variant="link" class="h-auto justify-start p-0 font-normal">
                <RouterLink :to="`/provider/edit/${item.target.provider.id}`">{{ item.target.provider.name }}</RouterLink>
              </Button>
              <Button as-child variant="link" class="h-auto justify-start p-0 font-mono text-xs">
                <RouterLink :to="`/model/edit/${item.target.id}`">{{ item.target.public_name }}</RouterLink>
              </Button>
            </div>
          </TableCell>
          <TableCell>
            <Badge variant="outline">{{ $t(`modelKinds.${item.logical_model.model_kind}`) }}</Badge>
          </TableCell>
          <TableCell>
            <Badge :variant="item.logical_model.is_enabled ? 'secondary' : 'outline'">
              {{ item.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
            </Badge>
          </TableCell>
          <TableCell>
            <div class="flex items-center justify-end gap-1">
              <Button variant="ghost" size="sm" :disabled="busyId === item.logical_model.id" @click="$emit('switch', item)">
                {{ $t("lifecycle.switch.action") }}
              </Button>
              <Button variant="ghost" size="sm" :disabled="busyId === item.logical_model.id" @click="$emit('edit', item.logical_model.id)">
                {{ $t("common.edit") }}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger as-child>
                  <Button variant="ghost" size="icon-sm" :aria-label="$t('common.more')"><MoreHorizontal /></Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuGroup>
                    <DropdownMenuItem @select="$emit('availability', item.logical_model.id)">{{ $t("logicalModelPage.availability.action") }}</DropdownMenuItem>
                    <DropdownMenuItem as-child>
                      <RouterLink :to="buildLogicalRecordLocation(item.logical_model.id)">{{ $t("logicalModelPage.actions.viewRecords") }}</RouterLink>
                    </DropdownMenuItem>
                    <DropdownMenuItem @select="$emit('rename', item)">{{ $t("logicalModelPage.rename.action") }}</DropdownMenuItem>
                  </DropdownMenuGroup>
                  <DropdownMenuSeparator />
                  <DropdownMenuGroup>
                    <DropdownMenuItem class="text-destructive" @select="$emit('delete', item)">{{ $t("common.delete") }}</DropdownMenuItem>
                  </DropdownMenuGroup>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
