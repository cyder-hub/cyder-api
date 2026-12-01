<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { MoreHorizontal } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Checkbox } from "@/components/ui/checkbox";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { ModelSummaryItem } from "@/services/types";
import { buildModelBillingView } from "../composables/modelBillingPresentation";
import DiagnosticStatusButton from "@/pages/provider-edit/components/DiagnosticStatusButton.vue";
import type { QuickDiagnosticDisplay } from "@/pages/provider-edit/types";

const props = defineProps<{
  models: ModelSummaryItem[];
  selectedIds?: Set<number>;
  logicalNamesByModelId: Map<number, string[]>;
  rateCardNameById: Map<number, string>;
  diagnosticStates: Record<number, QuickDiagnosticDisplay | undefined>;
}>();
defineEmits<{
  toggle: [id: number, checked: boolean];
  open: [id: number];
  quick: [model: ModelSummaryItem];
  advanced: [model: ModelSummaryItem];
}>();

const { t } = useI18n();
const billing = (model: ModelSummaryItem) =>
  buildModelBillingView(model, props.rateCardNameById);
</script>

<template>
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard
      v-for="model in models"
      :key="model.id"
      :title="model.public_name"
      :description="model.upstream_model_name || t('modelPage.noMappedModel')"
    >
      <template #title>
        <Button
          variant="link"
          class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 sm:h-auto"
          @click="$emit('open', model.id)"
        >
          {{ model.public_name }}
        </Button>
      </template>
      <template #header>
        <div class="flex items-center gap-2">
          <Badge
            :class="model.is_enabled && model.provider_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
            class="gap-1.5 text-[11px] font-medium"
          >
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="model.is_enabled && model.provider_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ t(model.is_enabled ? "common.enabled" : "common.disabled") }}
          </Badge>
          <Checkbox :model-value="selectedIds?.has(model.id) ?? false" :aria-label="t('modelBatch.selectModel',{name:model.public_name})" @update:model-value="$emit('toggle',model.id,$event===true)" />
        </div>
      </template>
      <div class="flex flex-col gap-3 text-sm">
        <div class="flex items-center justify-between gap-3">
          <span class="text-xs text-gray-500">{{ t("modelPage.table.provider") }}</span>
          <span class="truncate text-xs font-medium text-gray-800">{{ model.provider_name }}</span>
        </div>
        <div>
          <span class="text-xs text-gray-500">{{ t("modelPage.table.capabilities") }}</span>
          <div class="mt-1.5 flex flex-wrap gap-1.5">
            <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700">
              {{ t(`modelCapabilities.items.${capability}.label`) }}
            </Badge>
          </div>
        </div>
        <div class="flex items-start justify-between gap-3">
          <span class="text-xs text-gray-500">{{ t("modelPage.table.billing") }}</span>
          <div class="flex min-w-0 flex-wrap items-center justify-end gap-1.5">
            <Badge
              :variant="billing(model).mode === 'METERED' ? 'secondary' : 'outline'"
              class="text-[11px] font-medium"
            >
              {{
                t(
                  billing(model).mode === "METERED"
                    ? "modelPage.table.billingMetered"
                    : "modelPage.table.billingFree",
                )
              }}
            </Badge>
            <Badge v-if="billing(model).costPolicy !== 'NONE'" variant="outline" class="text-[11px]">
              {{ t(`modelPage.table.costPolicy.${billing(model).costPolicy}`) }}
            </Badge>
            <span
              v-for="name in billing(model).rateCardNames"
              :key="name"
              class="max-w-40 truncate font-mono text-xs text-gray-500"
            >
              {{ name }}
            </span>
            <span
              v-if="billing(model).unboundScenes.length"
              class="text-[11px] font-medium text-red-600"
            >
              {{ t("modelPage.table.billingUnbound") }}
            </span>
          </div>
        </div>
        <div v-if="logicalNamesByModelId.get(model.id)?.length" class="flex items-center justify-between gap-3">
          <span class="text-xs text-gray-500">{{ t("modelPage.logicalNames") }}</span>
          <div class="flex min-w-0 items-center justify-end gap-1.5">
            <span class="max-w-40 truncate text-right font-mono text-xs text-gray-700">{{ logicalNamesByModelId.get(model.id)?.[0] }}</span>
            <Popover v-if="(logicalNamesByModelId.get(model.id)?.length ?? 0) > 1">
              <PopoverTrigger as-child><Button variant="outline" size="sm" class="h-6 min-h-0 px-1.5 text-[11px] sm:h-6 sm:min-h-0">+{{ (logicalNamesByModelId.get(model.id)?.length ?? 1) - 1 }}</Button></PopoverTrigger>
              <PopoverContent class="w-64"><ul class="space-y-2 text-xs"><li v-for="name in logicalNamesByModelId.get(model.id)" :key="name" class="break-all font-mono">{{ name }}</li></ul></PopoverContent>
            </Popover>
          </div>
        </div>
      </div>

      <template #actions>
        <div class="flex w-full items-center justify-end gap-1">
          <DiagnosticStatusButton
            :state="diagnosticStates[model.id]?.status ?? 'unchecked'"
            :details="diagnosticStates[model.id]"
            :disabled="!model.is_enabled || !model.provider_enabled"
            :label="t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
            @run="$emit('quick', model)"
          />
          <Button variant="ghost" size="sm" @click="$emit('open', model.id)">{{ t("common.edit") }}</Button>
          <DropdownMenu>
            <DropdownMenuTrigger as-child><Button variant="ghost" size="icon-sm" :aria-label="t('common.more')"><MoreHorizontal class="h-4 w-4" /></Button></DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem @select="$emit('open', model.id)">{{ t("common.edit") }}</DropdownMenuItem>
              <DropdownMenuItem @select="$emit('advanced', model)">{{ t("providerEditPage.diagnostics.advancedAction") }}</DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </template>
    </MobileCrudCard>
  </div>
</template>
