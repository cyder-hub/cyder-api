<script setup lang="ts">
import { useI18n } from "vue-i18n";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { ModelSummaryItem } from "@/services/types";
import { TooltipProvider } from "@/components/ui/tooltip";
import ModelBillingCell from "./ModelBillingCell.vue";
import { sourceProfileLabel } from "@/pages/provider-edit/composables/sourceProfileContract";

defineProps<{
  models: ModelSummaryItem[];
  logicalNamesByModelId: Map<number, string[]>;
}>();
defineEmits<{
  open: [id: number];
  test: [model: ModelSummaryItem];
}>();

const { t } = useI18n();
</script>

<template>
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard
      v-for="model in models"
      :key="model.id"
      :title="model.public_name"
      :description="model.upstream_model_name || t('modelPage.noMappedModel')"
    >
      <div class="flex flex-col gap-3 text-sm">
        <div class="flex items-center justify-between gap-3">
          <span class="text-muted-foreground">{{ t("modelPage.table.billing") }}</span>
          <TooltipProvider :delay-duration="180"><ModelBillingCell :model="model" /></TooltipProvider>
        </div>
        <div class="flex items-center justify-between gap-3">
          <span class="text-muted-foreground">{{ t("modelPage.table.sourceConfig") }}</span>
          <Badge :variant="model.source_config.source_selection_mode === 'INHERIT_ALL' ? 'secondary' : 'outline'">
            {{ model.source_config.source_selection_mode === "INHERIT_ALL" ? t("modelPage.allSources") : model.source_config.bindings.map((source) => sourceProfileLabel(source.profile_type)).join(", ") }}
          </Badge>
        </div>
        <div v-if="logicalNamesByModelId.get(model.id)?.length" class="flex items-center justify-between gap-3">
          <span class="text-muted-foreground">{{ t("modelPage.logicalNames") }}</span>
          <div class="flex min-w-0 items-center justify-end gap-1.5">
            <span class="max-w-40 truncate text-right font-mono text-xs">{{ logicalNamesByModelId.get(model.id)?.[0] }}</span>
            <Popover v-if="(logicalNamesByModelId.get(model.id)?.length ?? 0) > 1">
              <PopoverTrigger as-child><Button variant="outline" size="sm">+{{ (logicalNamesByModelId.get(model.id)?.length ?? 1) - 1 }}</Button></PopoverTrigger>
              <PopoverContent class="w-64"><ul class="space-y-2 text-xs"><li v-for="name in logicalNamesByModelId.get(model.id)" :key="name" class="break-all font-mono">{{ name }}</li></ul></PopoverContent>
            </Popover>
          </div>
        </div>
      </div>

      <template #actions>
        <Button variant="ghost" size="sm" @click="$emit('test', model)">{{ t("modelPage.actions.test") }}</Button>
        <Button variant="ghost" size="sm" @click="$emit('open', model.id)">{{ t("common.edit") }}</Button>
      </template>
    </MobileCrudCard>
  </div>
</template>
