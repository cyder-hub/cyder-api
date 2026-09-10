<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import * as modelService from "@/services/models";
import { toastController } from "@/services/uiFeedback";
import type {
  BillingMode,
  ModelDetailResponse,
  ModelKind,
  UpstreamSource,
} from "@/services/types";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Drawer, DrawerContent, DrawerDescription, DrawerFooter, DrawerHeader, DrawerTitle } from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import ModelSourceConfigEditor from "@/components/model-source-config/ModelSourceConfigEditor.vue";
import {
  createSourceConfigDraft,
  toSourceConfigPayload,
  type SourceConfigDraft,
} from "@/components/model-source-config/sourceConfigViewModel";
import type { EditingModelData } from "../types";
import { MODEL_BILLING_MODES } from "@/pages/model/composables/modelBillingViewModel";

const props = defineProps<{
  open: boolean;
  providerId: number | null;
  sources: UpstreamSource[];
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  saved: [model: EditingModelData];
}>();

const { t } = useI18n();
const isOpen = computed({
  get: () => props.open,
  set: (value: boolean) => emit("update:open", value),
});
const modelName = ref("");
const realModelName = ref("");
const modelKind = ref<ModelKind>("CHAT");
const billingMode = ref<BillingMode>("FREE");
const isEnabled = ref(true);
const sourceConfigDraft = ref<SourceConfigDraft>(createSourceConfigDraft());
const isSaving = ref(false);
const error = ref<string | null>(null);

const resetDraft = () => {
  modelName.value = "";
  realModelName.value = "";
  modelKind.value = "CHAT";
  billingMode.value = "FREE";
  isEnabled.value = true;
  sourceConfigDraft.value = createSourceConfigDraft(null, props.sources);
  error.value = null;
};

watch(
  () => props.open,
  (open) => {
    if (open) resetDraft();
  },
);

const handleSave = async () => {
  if (isSaving.value) return;
  const normalizedName = modelName.value.trim();
  if (!normalizedName) {
    toastController.warn(t("modelEditPage.alert.nameRequired"));
    return;
  }
  if (props.providerId === null) {
    error.value = t("providerEditPage.alert.providerNotSavedForModel");
    return;
  }

  isSaving.value = true;
  error.value = null;
  try {
    const saved = await modelService.createModel({
      provider_id: props.providerId,
      public_name: normalizedName,
      upstream_model_name: realModelName.value.trim() || null,
      model_kind: modelKind.value,
      billing_mode: billingMode.value,
      is_enabled: isEnabled.value,
      source_config: toSourceConfigPayload(sourceConfigDraft.value),
    });
    let detail: ModelDetailResponse;
    try {
      detail = await modelService.getModelDetail(saved.id);
    } catch (caught: unknown) {
      const message = caught instanceof Error ? caught.message : t("common.unknownError");
      error.value = t("modelEditPage.alert.reloadAfterCreateFailed");
      toastController.error(t("modelEditPage.alert.reloadAfterCreateFailed"), message);
      emit("saved", {
        id: saved.id,
        revision: saved.revision,
        provider_id: props.providerId,
        public_name: saved.public_name,
        upstream_model_name: saved.upstream_model_name,
        model_kind: saved.model_kind,
        billing_mode: saved.billing_mode,
        billing_readiness: saved.billing_readiness,
        rate_card: saved.rate_card,
        is_enabled: saved.is_enabled,
        direct_access_enabled: saved.direct_access_enabled,
        source_config: saved.source_config,
      });
      isOpen.value = false;
      return;
    }
    toastController.success(t("modelEditPage.alert.createSuccess"));
    emit("saved", {
      id: detail.model.id,
      revision: detail.model.revision,
      provider_id: props.providerId,
      public_name: detail.model.public_name,
      upstream_model_name: detail.model.upstream_model_name,
      model_kind: detail.model.model_kind,
      billing_mode: detail.model.billing_mode,
      billing_readiness: detail.billing_readiness,
      rate_card: detail.rate_card,
      is_enabled: detail.model.is_enabled,
      direct_access_enabled: detail.model.direct_access_enabled,
      source_config: detail.source_config,
    });
    isOpen.value = false;
  } catch (caught: unknown) {
    const message = caught instanceof Error ? caught.message : t("common.unknownError");
    error.value = message;
    toastController.error(t("modelEditPage.alert.createFailed", { error: message }));
  } finally {
    isSaving.value = false;
  }
};
</script>

<template>
  <Drawer direction="right" v-model:open="isOpen">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("modelEditPage.createTitle") }}
        </DrawerTitle>
        <DrawerDescription class="text-sm leading-5 text-gray-500">
          {{ t("modelEditPage.createDescription") }}
        </DrawerDescription>
      </DrawerHeader>

      <div class="min-h-0 flex-1 space-y-6 overflow-y-auto px-4 py-4 sm:px-6">
        <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div class="grid gap-1.5">
              <Label for="create-model-name" class="text-gray-700">
                {{ t("modelEditPage.labelModelName") }}
                <span class="ml-0.5 text-red-500">*</span>
              </Label>
              <Input id="create-model-name" v-model="modelName" autofocus />
            </div>
            <div class="grid gap-1.5">
              <Label for="create-real-model-name" class="text-gray-700">
                {{ t("modelEditPage.labelRealModelName") }}
              </Label>
              <Input id="create-real-model-name" v-model="realModelName" />
            </div>
            <div class="grid gap-1.5 sm:col-span-2">
              <Label class="text-gray-700">
                {{ t("modelEditPage.labelModelKind") }}
                <span class="ml-0.5 text-red-500">*</span>
              </Label>
              <Select v-model="modelKind">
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
                {{ t("modelEditPage.modelKindCreateHelp") }}
              </p>
            </div>
            <div class="grid gap-1.5 sm:col-span-2">
              <Label for="create-model-billing-mode" class="text-gray-700">
                {{ t("modelBilling.label") }}
                <span class="ml-0.5 text-red-500">*</span>
              </Label>
              <Select v-model="billingMode">
                <SelectTrigger id="create-model-billing-mode" class="w-full">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                    {{ t(`modelBilling.mode.${mode}`) }}
                  </SelectItem>
                </SelectContent>
              </Select>
              <p class="text-xs leading-5 text-gray-500">
                {{ t(`modelBilling.modeHelp.${billingMode}`) }}
              </p>
              <p class="text-xs leading-5 text-gray-500">
                {{ t("modelBilling.futureOnlyHelp") }}
              </p>
            </div>
          </div>

          <div class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5">
            <Label for="create-model-enabled" class="cursor-pointer text-gray-700">
              {{ t("modelEditPage.labelEnabled") }}
            </Label>
            <Checkbox id="create-model-enabled" v-model="isEnabled" />
          </div>
        </section>

        <ModelSourceConfigEditor
          v-model="sourceConfigDraft"
          :sources="sources"
          :show-save="false"
          :show-explain="false"
        />

        <div
          v-if="error"
          class="rounded-lg border border-red-200 bg-red-50 px-3.5 py-3 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 sm:flex-row sm:justify-end">
        <Button variant="outline" class="w-full sm:w-auto" :disabled="isSaving" @click="isOpen = false">
          {{ t("common.cancel") }}
        </Button>
        <Button class="w-full sm:w-auto" :disabled="isSaving" @click="handleSave">
          <Loader2 v-if="isSaving" class="mr-1.5 h-4 w-4 animate-spin" />
          {{ t("common.save") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
