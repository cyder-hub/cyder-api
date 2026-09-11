<script setup lang="ts">
import { MoreHorizontal } from "lucide-vue-next";
import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard v-for="item in items" :key="item.logical_model.id" :title="item.logical_model.public_name">
      <template #header>
        <Badge variant="outline">{{ $t(`modelKinds.${item.logical_model.model_kind}`) }}</Badge>
        <Badge :variant="item.logical_model.is_enabled ? 'secondary' : 'outline'">
          {{ item.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
        </Badge>
      </template>

      <dl class="space-y-2 text-xs">
        <div class="flex items-start justify-between gap-3">
          <dt class="text-muted-foreground">{{ $t("logicalModelPage.table.target") }}</dt>
          <dd class="min-w-0 text-right">
            <Button as-child variant="link" class="h-auto justify-end p-0 text-xs">
              <RouterLink :to="`/provider/edit/${item.target.provider.id}`">{{ item.target.provider.name }}</RouterLink>
            </Button>
            <Button as-child variant="link" class="ml-2 h-auto justify-end p-0 font-mono text-xs">
              <RouterLink :to="`/model/edit/${item.target.id}`">{{ item.target.public_name }}</RouterLink>
            </Button>
          </dd>
        </div>
      </dl>

      <template #actions>
        <div class="flex items-center gap-1">
          <Button variant="outline" size="sm" class="flex-1" :disabled="busyId === item.logical_model.id" @click="$emit('switch', item)">
            {{ $t("lifecycle.switch.action") }}
          </Button>
          <Button variant="outline" size="sm" class="flex-1" :disabled="busyId === item.logical_model.id" @click="$emit('edit', item.logical_model.id)">
            {{ $t("common.edit") }}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button variant="ghost" size="icon-sm" :aria-label="$t('common.more')"><MoreHorizontal /></Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem @select="$emit('availability', item.logical_model.id)">{{ $t("logicalModelPage.availability.action") }}</DropdownMenuItem>
              <DropdownMenuItem as-child><RouterLink :to="buildLogicalRecordLocation(item.logical_model.id)">{{ $t("logicalModelPage.actions.viewRecords") }}</RouterLink></DropdownMenuItem>
              <DropdownMenuItem @select="$emit('rename', item)">{{ $t("logicalModelPage.rename.action") }}</DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem class="text-destructive focus:text-destructive" @select="$emit('delete', item)">{{ $t("common.delete") }}</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </template>
    </MobileCrudCard>
  </div>
</template>
