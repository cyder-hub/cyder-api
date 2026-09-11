<template>
  <section class="flex flex-col gap-4">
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
              <SelectGroup>
                <SelectItem v-for="kind in ['CHAT', 'EMBEDDING', 'RERANK']" :key="kind" :value="kind">
                  {{ t(`modelKinds.${kind}`) }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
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
              <SelectGroup>
                <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                  {{ t(`modelBilling.mode.${mode}`) }}
                </SelectItem>
              </SelectGroup>
            </SelectContent>
          </Select>
        </div>
      </div>

      <div class="flex items-center justify-between border-b border-border py-3">
        <Label for="is_enabled" class="cursor-pointer text-gray-700">
          {{ t("modelEditPage.labelEnabled") }}
        </Label>
        <Switch id="is_enabled" v-model="editingData.is_enabled" />
      </div>

      <div class="flex items-center justify-between gap-4 border-b border-border py-3">
        <div class="min-w-0">
          <Label for="is_direct_access_enabled" class="cursor-pointer text-gray-700">
            {{ t("modelEditPage.labelDirectAccess") }}
          </Label>
        </div>
        <Switch
          id="is_direct_access_enabled"
          v-model="editingData.direct_access_enabled"
          class="mt-0.5 shrink-0"
        />
      </div>

  </section>
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";

import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectGroup,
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
