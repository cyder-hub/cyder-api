<script setup lang="ts">
import { useI18n } from "vue-i18n";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { ModelSummaryItem } from "@/services/types";
import { buildModelBillingView } from "../composables/modelBillingPresentation";

const props = defineProps<{
  models: ModelSummaryItem[];
  logicalNamesByModelId: Map<number, string[]>;
  rateCardNameById: Map<number, string>;
}>();
defineEmits<{
  open: [id: number];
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
      <div class="flex flex-col gap-3 text-sm">
        <div>
          <span class="text-xs text-muted-foreground">{{ t("modelPage.table.capabilities") }}</span>
          <div class="mt-1.5 flex flex-wrap gap-1.5">
            <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="text-[11px]">
              {{ t(`modelCapabilities.items.${capability}.label`) }}
            </Badge>
          </div>
        </div>
        <div class="flex items-start justify-between gap-3">
          <span class="text-muted-foreground">{{ t("modelPage.table.billing") }}</span>
          <div class="flex min-w-0 flex-wrap items-center justify-end gap-1.5">
            <Badge
              :variant="billing(model).mode === 'METERED' ? 'secondary' : 'outline'"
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
            <span
              v-for="name in billing(model).rateCardNames"
              :key="name"
              class="max-w-40 truncate font-mono text-xs text-muted-foreground"
            >
              {{ name }}
            </span>
            <span
              v-if="billing(model).unboundScenes.length"
              class="text-[11px] text-destructive"
            >
              {{ t("modelPage.table.billingUnbound") }}
            </span>
          </div>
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
        <Button variant="ghost" size="sm" @click="$emit('open', model.id)">{{ t("common.edit") }}</Button>
      </template>
    </MobileCrudCard>
  </div>
</template>
