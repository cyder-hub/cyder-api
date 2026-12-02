<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import ProviderModelLogicalLinks from "@/pages/provider-edit/components/ProviderModelLogicalLinks.vue";
import type { LogicalModelDetail, ProviderModelDetail } from "@/services/types";
defineProps<{ models: ProviderModelDetail[]; logicalModels: LogicalModelDetail[]; logicalLoading: boolean; logicalError: string | null }>();
</script>
<template>
  <div class="divide-y divide-gray-100 rounded-lg border border-gray-100">
    <article
      v-for="model in models"
      :key="model.id"
      :data-provider-model="model.id"
      class="grid min-w-0 gap-3 px-3.5 py-3 transition-colors hover:bg-gray-50/60 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]"
    >
      <div class="min-w-0 space-y-1">
        <p class="break-all font-mono text-sm font-semibold text-gray-900">{{ model.public_name }}</p>
        <p class="break-all font-mono text-xs text-gray-500">{{ model.upstream_model_name }}</p>
        <ProviderModelLogicalLinks :model-id="model.id" :logical-models="logicalModels" :loading="logicalLoading" :error="logicalError" />
      </div>
      <div class="flex min-w-0 flex-wrap content-start gap-1.5">
        <Badge
          v-for="capability in model.capabilities"
          :key="capability"
          variant="outline"
          class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700"
        >
          {{ $t(`modelCapabilities.items.${capability}.label`) }}
        </Badge>
        <Badge
          v-for="operation in model.channel_operations.filter((item) => item.executable)"
          :key="operation.operation"
          variant="secondary"
          class="bg-gray-100 text-[11px] font-normal text-gray-700"
        >
          {{ $t(`modelOperations.${operation.operation}`) }}
        </Badge>
      </div>
      <div class="flex flex-wrap items-start gap-1.5 sm:justify-end">
        <Badge
          :class="model.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
          class="gap-1.5 font-medium"
        >
          <span
            class="h-1.5 w-1.5 shrink-0 rounded-full"
            :class="model.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
          />
          {{ $t(model.is_enabled ? 'common.enabled' : 'common.disabled') }}
        </Badge>
        <slot name="actions" :model="model" />
      </div>
    </article>
  </div>
</template>
