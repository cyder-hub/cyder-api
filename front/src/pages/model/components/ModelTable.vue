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
  <div class="app-table-region overflow-hidden rounded-lg border border-border bg-background">
    <Table scroll>
      <TableHeader sticky>
        <TableRow class="bg-muted/50 hover:bg-muted/50">
          <TableHead class="w-12">{{ t("modelBatch.select") }}</TableHead>
          <TableHead>{{ t("modelPage.table.model") }}</TableHead>
          <TableHead>{{ t("modelPage.table.realModel") }}</TableHead>
          <TableHead>{{ t("modelPage.table.capabilities") }}</TableHead>
          <TableHead>{{ t("modelPage.table.operations") }}</TableHead>
          <TableHead>{{ t("modelPage.table.billing") }}</TableHead>
          <TableHead>{{ t("modelPage.logicalNames") }}</TableHead>
          <TableHead class="text-right">{{ t("common.actions") }}</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        <TableRow v-for="model in models" :key="model.id" :data-model-id="model.id">
          <TableCell><Checkbox :model-value="selectedIds?.has(model.id) ?? false" :aria-label="t('modelBatch.selectModel', {name:model.public_name})" @update:model-value="$emit('toggle',model.id,$event===true)" /></TableCell>
          <TableCell class="font-mono text-sm font-medium">{{ model.public_name }}</TableCell>
          <TableCell class="font-mono text-xs text-muted-foreground">
            {{ model.upstream_model_name || t("common.notAvailable") }}
          </TableCell>
          <TableCell>
            <div class="flex max-w-md flex-wrap gap-1.5">
              <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="text-[11px]">
                {{ t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap gap-1.5">
              <Badge
                v-for="operation in model.channel_operations.filter((item) => item.executable)"
                :key="operation.operation"
                variant="secondary"
                class="text-[11px]"
              >
                {{ t(`modelOperations.${operation.operation}`) }}
              </Badge>
            </div>
          </TableCell>
          <TableCell>
            <div class="flex flex-wrap items-center gap-1.5">
              <Badge
                :variant="
                  billing(model).mode === 'METERED' ? 'secondary' : 'outline'
                "
                class="text-[11px]"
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
                v-if="billing(model).rateCardNames.length"
                class="max-w-40 truncate text-xs text-muted-foreground"
              >
                {{ billing(model).rateCardNames[0] }}
              </span>
              <Popover v-if="billing(model).rateCardNames.length > 1">
                <PopoverTrigger as-child>
                  <Button variant="outline" size="sm">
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
                class="text-[11px] text-destructive"
              >
                {{ t("modelPage.table.billingUnbound") }}
              </span>
            </div>
          </TableCell>
          <TableCell>
            <template v-if="logicalNamesByModelId.get(model.id)?.length">
              <div class="flex items-center gap-1.5">
                <span class="max-w-48 truncate text-sm">{{ logicalNamesByModelId.get(model.id)?.[0] }}</span>
                <Popover v-if="(logicalNamesByModelId.get(model.id)?.length ?? 0) > 1">
                  <PopoverTrigger as-child>
                    <Button variant="outline" size="sm">+{{ (logicalNamesByModelId.get(model.id)?.length ?? 1) - 1 }}</Button>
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
          <TableCell>
            <div class="flex items-center justify-end gap-1">
              <DiagnosticStatusButton
                :state="diagnosticStates[model.id]?.status ?? 'unchecked'"
                :details="diagnosticStates[model.id]"
                :disabled="!model.is_enabled || !model.provider_enabled"
                :label="t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
                @run="$emit('quick', model)"
              />
              <DropdownMenu>
                <DropdownMenuTrigger as-child><Button variant="ghost" size="icon-sm" :aria-label="t('common.more')"><MoreHorizontal class="h-4 w-4" /></Button></DropdownMenuTrigger>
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
