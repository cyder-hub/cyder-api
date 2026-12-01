<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { MoreHorizontal } from "lucide-vue-next";

import { Checkbox } from "@/components/ui/checkbox";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
  <div class="app-table-region overflow-hidden rounded-xl border border-gray-200/80 bg-white">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
          <TableHead class="w-10 px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelBatch.select") }}</TableHead>
          <TableHead class="px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelPage.table.model") }}</TableHead>
          <TableHead class="px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelPage.table.capabilities") }}</TableHead>
          <TableHead class="px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelPage.table.operations") }}</TableHead>
          <TableHead class="px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelPage.table.billing") }}</TableHead>
          <TableHead class="px-2.5 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("modelPage.logicalNames") }}</TableHead>
          <TableHead class="px-2.5 text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow
          v-for="model in models"
          :key="model.id"
          :data-model-id="model.id"
          class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
        >
          <TableCell class="px-2.5">
            <Checkbox :model-value="selectedIds?.has(model.id) ?? false" :aria-label="t('modelBatch.selectModel', {name:model.public_name})" @update:model-value="$emit('toggle',model.id,$event===true)" />
          </TableCell>
          <TableCell class="max-w-52 px-2.5 whitespace-normal">
            <div class="min-w-0 space-y-0.5">
              <div class="flex items-center gap-1.5">
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="model.is_enabled && model.provider_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                <Button
                  variant="link"
                  class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
                  @click="$emit('open', model.id)"
                >
                  {{ model.public_name }}
                </Button>
              </div>
              <div class="flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-xs text-gray-500">
                <span class="truncate font-medium text-gray-600">{{ model.provider_name }}</span>
                <span v-if="!model.is_enabled" class="rounded bg-gray-100 px-1.5 py-0.2 text-[10px] text-gray-600">
                  {{ t("common.disabled") }}
                </span>
              </div>
              <p
                v-if="model.upstream_model_name && model.upstream_model_name !== model.public_name"
                class="truncate font-mono text-[11px] text-gray-400"
              >
                {{ model.upstream_model_name }}
              </p>
            </div>
          </TableCell>
          <TableCell class="px-2.5 whitespace-normal">
            <div class="flex max-w-44 flex-wrap gap-1">
              <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700">
                {{ t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell class="px-2.5 whitespace-normal">
            <div class="flex max-w-32 flex-wrap gap-1">
              <Badge
                v-for="operation in model.channel_operations.filter((item) => item.executable)"
                :key="operation.operation"
                variant="secondary"
                class="bg-gray-100 text-[11px] font-normal text-gray-700"
              >
                {{ t(`modelOperations.${operation.operation}`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell class="px-2.5 whitespace-normal">
            <div class="flex max-w-48 flex-wrap items-center gap-1">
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
              <Badge v-if="billing(model).costPolicy !== 'NONE'" variant="outline" class="border-gray-200/80 text-[11px] font-normal text-gray-600">
                {{ t(`modelPage.table.costPolicy.${billing(model).costPolicy}`) }}
              </Badge>
              <span
                v-if="billing(model).rateCardNames.length"
                class="max-w-32 truncate text-xs text-gray-500"
              >
                {{ billing(model).rateCardNames[0] }}
              </span>
              <Popover v-if="billing(model).rateCardNames.length > 1">
                <PopoverTrigger as-child>
                  <Button variant="outline" size="sm" class="h-6 min-h-0 px-1.5 text-[11px] sm:h-6 sm:min-h-0">
                    +{{ billing(model).rateCardNames.length - 1 }}
                  </Button>
                </PopoverTrigger>
                <PopoverContent class="w-64">
                  <ul class="flex flex-col gap-2 text-xs">
                    <li
                      v-for="binding in billing(model).bindings"
                      :key="`${binding.scene}-${binding.rateCardId}`"
                      class="break-all"
                    >
                      <span class="text-muted-foreground">
                        {{ t(`modelCapabilities.items.${binding.scene}.label`) }}
                      </span>
                      <span class="ml-1 font-mono">
                        {{ binding.name ?? `#${binding.rateCardId}` }}
                      </span>
                    </li>
                  </ul>
                </PopoverContent>
              </Popover>
              <span
                v-if="billing(model).unboundScenes.length"
                class="text-[11px] font-medium text-red-600"
              >
                {{ t("modelPage.table.billingUnbound") }}
              </span>
            </div>
          </TableCell>
          <TableCell class="px-2.5">
            <template v-if="logicalNamesByModelId.get(model.id)?.length">
              <div class="flex items-center gap-1.5">
                <span class="max-w-36 truncate font-mono text-xs text-gray-700">{{ logicalNamesByModelId.get(model.id)?.[0] }}</span>
                <Popover v-if="(logicalNamesByModelId.get(model.id)?.length ?? 0) > 1">
                  <PopoverTrigger as-child>
                    <Button variant="outline" size="sm" class="h-6 min-h-0 px-1.5 text-[11px] sm:h-6 sm:min-h-0">+{{ (logicalNamesByModelId.get(model.id)?.length ?? 1) - 1 }}</Button>
                  </PopoverTrigger>
                  <PopoverContent class="w-64">
                    <ul class="flex flex-col gap-2 text-sm">
                      <li v-for="name in logicalNamesByModelId.get(model.id)" :key="name" class="break-all font-mono text-xs">
                        {{ name }}
                      </li>
                    </ul>
                  </PopoverContent>
                </Popover>
              </div>
            </template>
          </TableCell>
          <TableCell class="px-2.5">
            <div class="flex items-center justify-end gap-0.5">
              <DiagnosticStatusButton
                :state="diagnosticStates[model.id]?.status ?? 'unchecked'"
                :details="diagnosticStates[model.id]"
                :disabled="!model.is_enabled || !model.provider_enabled"
                :label="t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
                @run="$emit('quick', model)"
              />
              <Button variant="ghost" size="sm" class="h-8 px-2 text-xs text-gray-700 hover:text-gray-950" @click="$emit('open', model.id)">
                {{ t("common.edit") }}
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger as-child>
                  <Button variant="ghost" size="icon-sm" class="h-8 w-8 text-gray-500 hover:text-gray-900" :aria-label="t('common.more')">
                    <MoreHorizontal class="h-4 w-4" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end">
                  <DropdownMenuItem @select="$emit('open', model.id)">{{ t("common.edit") }}</DropdownMenuItem>
                  <DropdownMenuItem @select="$emit('advanced', model)">{{ t("providerEditPage.diagnostics.advancedAction") }}</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
          </TableCell>
        </TableRow>
      </TableBody>
    </Table>
  </div>
</template>
