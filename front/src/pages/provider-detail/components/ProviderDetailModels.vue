<script setup lang="ts">
import { Badge } from "@/components/ui/badge";
import ProviderModelLogicalLinks from "@/pages/provider-edit/components/ProviderModelLogicalLinks.vue";
import type { LogicalModelDetail, ProviderModelDetail } from "@/services/types";
defineProps<{ models: ProviderModelDetail[]; logicalModels: LogicalModelDetail[]; logicalLoading: boolean; logicalError: string | null }>();
</script>
<template>
  <div class="divide-y">
    <article v-for="model in models" :key="model.id" :data-provider-model="model.id" class="grid min-w-0 gap-2 py-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_auto]">
      <div class="min-w-0 space-y-1">
        <p class="break-all font-mono text-sm font-medium">{{ model.public_name }}</p>
        <p class="break-all font-mono text-xs text-muted-foreground">{{ model.upstream_model_name }}</p>
        <ProviderModelLogicalLinks :model-id="model.id" :logical-models="logicalModels" :loading="logicalLoading" :error="logicalError" />
      </div>
      <div class="flex min-w-0 flex-wrap content-start gap-1.5">
        <Badge v-for="capability in model.capabilities" :key="capability" variant="outline">{{ $t(`modelCapabilities.items.${capability}.label`) }}</Badge>
        <Badge v-for="operation in model.channel_operations.filter((item) => item.executable)" :key="operation.operation" variant="secondary">{{ $t(`modelOperations.${operation.operation}`) }}</Badge>
      </div>
      <div class="flex flex-wrap items-start gap-2">
        <Badge :variant="model.is_enabled ? 'secondary' : 'outline'">{{ $t(model.is_enabled ? 'common.enabled' : 'common.disabled') }}</Badge>
        <slot name="actions" :model="model" />
      </div>
    </article>
  </div>
</template>
