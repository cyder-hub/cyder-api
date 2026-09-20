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
      <template #header>
        <Badge variant="outline" class="text-[11px]">{{ $t(`logicalModelPage.policy.${item.capability_policy.mode}`) }}</Badge>
        <Badge :variant="item.is_enabled ? 'secondary' : 'outline'">
          {{ item.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
        </Badge>
      </template>
      <div class="space-y-3 text-sm">
        <div>
          <p class="text-xs text-gray-500">{{ $t("logicalModelPage.table.target") }}</p>
          <p class="mt-1">{{ target(item.target_model_id)?.provider_name }} · <span class="font-mono text-xs">{{ target(item.target_model_id)?.public_name }}</span></p>
        </div>
        <div class="flex flex-wrap gap-1.5">
          <Badge v-for="capability in item.effective_capabilities" :key="capability" variant="secondary" class="text-[11px]">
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
