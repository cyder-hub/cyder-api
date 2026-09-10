<template>
  <div class="grid grid-cols-1 gap-3">
    <MobileCrudCard
      v-for="model in models"
      :key="model.id"
      :title="model.public_name"
      :description="model.upstream_model_name || t('modelPage.noMappedModel')"
    >
      <template #header>
        <Badge variant="outline" class="font-mono text-[11px]">
          {{ t(`modelKinds.${model.model_kind}`) }}
        </Badge>
        <Badge :variant="model.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[11px]">
          {{ model.is_enabled ? t("common.yes") : t("common.no") }}
        </Badge>
      </template>

      <div class="grid grid-cols-1 gap-2 text-xs text-gray-500">
        <div class="flex items-center justify-between rounded-lg border border-gray-100 px-3 py-2.5">
          <span>{{ t("modelPage.table.provider") }}</span>
          <span class="max-w-[12rem] truncate font-mono text-gray-700">
            {{ model.provider_name }} / {{ model.provider_key }}
          </span>
        </div>
        <div class="rounded-lg border border-gray-100 px-3 py-2.5">
          <span>{{ t("modelPage.table.billing") }}</span>
          <ModelBillingStatus
            class="mt-2"
            :billing-mode="model.billing_mode"
            :readiness="model.billing_readiness"
          />
        </div>
        <div class="flex items-center justify-between rounded-lg border border-gray-100 px-3 py-2.5">
          <span>{{ t("modelPage.table.realModel") }}</span>
          <span class="max-w-[12rem] truncate font-mono text-gray-700">
            {{ model.upstream_model_name || t("common.notAvailable") }}
          </span>
        </div>
        <div class="rounded-lg border border-gray-100 px-3 py-2.5">
          <span>{{ t("modelPage.table.sourceConfig") }}</span>
          <div class="mt-2 flex flex-wrap items-center gap-1.5">
            <Badge variant="secondary" class="font-mono text-[11px]">
              {{ model.source_config.source_selection_mode }}
            </Badge>
            <span class="font-mono text-xs text-gray-500">
              {{ model.source_config.declared_source_count }}
            </span>
            <Badge
              v-if="model.source_config.warnings.length > 0"
              variant="outline"
              class="font-mono text-[11px] text-gray-600"
            >
              {{ t("modelPage.sourceWarnings", { count: model.source_config.warnings.length }) }}
            </Badge>
          </div>
        </div>
        <div class="rounded-lg border border-gray-100 px-3 py-2.5">
          <span>{{ t("modelPage.table.rateCard") }}</span>
          <ModelRateCardStatus class="mt-2" :rate-card="model.rate_card" />
        </div>
      </div>

      <template #actions>
        <Button variant="ghost" size="sm" class="w-full justify-center" @click="$emit('cost', model.id)">
          <BadgeDollarSign class="mr-1.5 h-3.5 w-3.5" />
          {{ t("modelPage.actions.viewCosts") }}
        </Button>
        <Button variant="ghost" size="sm" class="w-full justify-center" @click="$emit('open', model.id)">
          <Pencil class="mr-1.5 h-3.5 w-3.5" />
          {{ t("common.edit") }}
        </Button>
      </template>
    </MobileCrudCard>
  </div>
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";
import { BadgeDollarSign, Pencil } from "lucide-vue-next";

import MobileCrudCard from "@/components/MobileCrudCard.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { ModelSummaryItem } from "@/services/types";
import ModelBillingStatus from "./ModelBillingStatus.vue";
import ModelRateCardStatus from "./ModelRateCardStatus.vue";

defineProps<{
  models: ModelSummaryItem[];
}>();

defineEmits<{
  open: [id: number];
  cost: [id: number];
}>();

const { t } = useI18n();
</script>
