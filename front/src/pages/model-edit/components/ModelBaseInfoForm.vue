<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <SectionHeader :title="t('common.basicInfo')" />
      <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <div class="grid gap-1.5">
          <Label for="public_name" class="text-gray-700">
            {{ t("modelEditPage.labelModelName") }}
            <span class="text-red-500 ml-0.5">*</span>
          </Label>
          <Input id="public_name" v-model="editingData.public_name" />
        </div>

        <div class="grid gap-1.5">
          <Label for="upstream_model_name" class="text-gray-700">
            {{ t("modelEditPage.labelRealModelName") }}
          </Label>
          <Input id="upstream_model_name" v-model="editingData.upstream_model_name" />
        </div>

        <div class="grid gap-1.5 sm:col-span-2">
          <Label class="text-gray-700">{{ t("modelEditPage.labelModelKind") }}</Label>
          <Select v-model="editingData.model_kind" disabled>
            <SelectTrigger class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="kind in ['CHAT', 'EMBEDDING', 'RERANK']" :key="kind" :value="kind">
                {{ t(`modelKinds.${kind}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <p class="text-xs leading-5 text-gray-500">
            {{ t("modelEditPage.modelKindImmutableHelp") }}
          </p>
        </div>

        <div class="grid gap-1.5 sm:col-span-2">
          <Label for="model-billing-mode" class="text-gray-700">
            {{ t("modelBilling.label") }}
          </Label>
          <Select v-model="editingData.billing_mode">
            <SelectTrigger id="model-billing-mode" class="w-full">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                {{ t(`modelBilling.mode.${mode}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <p class="text-xs leading-5 text-gray-500">
            {{ t(`modelBilling.modeHelp.${editingData.billing_mode}`) }}
          </p>
          <p class="text-xs leading-5 text-gray-500">
            {{ t("modelBilling.futureOnlyHelp") }}
          </p>
        </div>
      </div>

      <div class="flex items-center justify-between p-3.5 border border-gray-200 rounded-lg">
        <Label for="is_enabled" class="cursor-pointer text-gray-700">
          {{ t("modelEditPage.labelEnabled") }}
        </Label>
        <Checkbox id="is_enabled" v-model="editingData.is_enabled" />
      </div>

      <div class="flex items-start justify-between gap-4 p-3.5 border border-gray-200 rounded-lg">
        <div class="min-w-0">
          <Label for="is_direct_access_enabled" class="cursor-pointer text-gray-700">
            {{ t("modelEditPage.labelDirectAccess") }}
          </Label>
          <p class="mt-1 text-xs leading-5 text-gray-500">
            {{ t("modelEditPage.directAccessHelp") }}
          </p>
        </div>
        <Checkbox
          id="is_direct_access_enabled"
          v-model="editingData.direct_access_enabled"
          class="mt-0.5 shrink-0"
        />
      </div>

  </section>
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { EditingModelData } from "../types";
import { MODEL_BILLING_MODES } from "@/pages/model/composables/modelBillingViewModel";

const editingData = defineModel<EditingModelData>("editingData", {
  required: true,
});

const { t } = useI18n();
</script>
