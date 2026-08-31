<script setup lang="ts">
import { Pencil, Repeat2, Signature, Trash2 } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { LogicalModelDetail } from "@/services/types";

defineProps<{
  items: LogicalModelDetail[];
  busyId: number | null;
}>();

defineEmits<{
  edit: [id: number];
  rename: [item: LogicalModelDetail];
  switch: [item: LogicalModelDetail];
  delete: [item: LogicalModelDetail];
}>();
</script>

<template>
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard
      v-for="item in items"
      :key="item.logical_model.id"
      :title="item.logical_model.name"
      :description="item.logical_model.description || $t('logicalModelPage.noDescription')"
    >
      <template #header>
        <Badge variant="outline" class="font-mono text-[11px]">
          {{ $t(`modelKinds.${item.logical_model.model_kind}`) }}
        </Badge>
        <Badge :variant="item.logical_model.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[11px]">
          {{ item.logical_model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
        </Badge>
      </template>

      <dl class="divide-y divide-gray-100 text-xs">
        <div class="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-3 py-2.5 first:pt-0">
          <dt class="text-gray-500">{{ $t("logicalModelPage.table.target") }}</dt>
          <dd class="min-w-0 text-right">
            <p class="truncate font-mono text-gray-800">{{ item.target.model_name }}</p>
            <p class="mt-1 truncate text-gray-500">{{ item.target.provider.name }} · #{{ item.target.id }}</p>
          </dd>
        </div>
        <div class="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-3 py-2.5">
          <dt class="text-gray-500">{{ $t("logicalModelPage.table.targetState") }}</dt>
          <dd class="text-right text-gray-700">
            {{ item.target.is_enabled && item.target.provider.is_enabled ? $t("common.enabled") : $t("logicalModelPage.targetInactive") }}
          </dd>
        </div>
        <div class="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-3 py-2.5 last:pb-0">
          <dt class="text-gray-500">{{ $t("logicalModelPage.table.revision") }}</dt>
          <dd class="text-right font-mono text-gray-700">v{{ item.logical_model.revision }}</dd>
        </div>
      </dl>

      <template #actions>
        <Button
          variant="ghost"
          size="sm"
          class="w-full justify-center"
          :disabled="busyId === item.logical_model.id"
          @click="$emit('rename', item)"
        >
          <Signature class="mr-1.5 h-3.5 w-3.5" />
          {{ $t("logicalModelPage.rename.action") }}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          class="w-full justify-center"
          :disabled="busyId === item.logical_model.id"
          @click="$emit('switch', item)"
        >
          <Repeat2 class="mr-1.5 h-3.5 w-3.5" />
          {{ $t("lifecycle.switch.action") }}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          class="w-full justify-center"
          :disabled="busyId === item.logical_model.id"
          @click="$emit('edit', item.logical_model.id)"
        >
          <Pencil class="mr-1.5 h-3.5 w-3.5" />
          {{ $t("common.edit") }}
        </Button>
        <Button
          variant="ghost"
          size="sm"
          class="w-full justify-center text-red-600 hover:bg-red-50 hover:text-red-700"
          :disabled="busyId === item.logical_model.id"
          @click="$emit('delete', item)"
        >
          <Trash2 class="mr-1.5 h-3.5 w-3.5" />
          {{ $t("common.delete") }}
        </Button>
      </template>
    </MobileCrudCard>
  </div>
</template>
