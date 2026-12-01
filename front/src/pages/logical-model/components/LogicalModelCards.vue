<script setup lang="ts">
import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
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
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard v-for="item in items" :key="item.id" :title="item.public_name" :description="item.description || undefined">
      <template #title>
        <Button
          variant="link"
          class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 sm:h-auto"
          :disabled="busyId === item.id"
          @click="$emit('edit', item.id)"
        >
          {{ item.public_name }}
        </Button>
      </template>
      <template #header>
        <div class="flex flex-wrap items-center justify-end gap-1.5">
          <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-medium text-gray-700">{{ $t(`logicalModelPage.policy.${item.capability_policy.mode}`) }}</Badge>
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
        </div>
      </template>
      <div class="space-y-3 text-sm">
        <div>
          <p class="text-xs text-gray-500">{{ $t("logicalModelPage.table.target") }}</p>
          <p class="mt-1 font-medium text-gray-900">{{ target(item.target_model_id)?.provider_name }} · <span class="font-mono text-xs font-normal text-gray-600">{{ target(item.target_model_id)?.public_name }}</span></p>
        </div>
        <div class="flex flex-wrap gap-1">
          <Badge v-for="capability in item.effective_capabilities" :key="capability" variant="secondary" class="bg-gray-100 text-[11px] font-normal text-gray-700">
            {{ $t(`modelCapabilities.items.${capability}.label`) }}
          </Badge>
        </div>
      </div>
      <template #actions>
        <Button variant="outline" size="sm" class="flex-1" :disabled="busyId === item.id" @click="$emit('availability', item.id)">
          {{ $t("logicalModelPage.availability.action") }}
        </Button>
        <Button variant="outline" size="sm" class="flex-1" :disabled="busyId === item.id" @click="$emit('edit', item.id)">
          {{ $t("common.edit") }}
        </Button>
      </template>
    </MobileCrudCard>
  </div>
</template>
