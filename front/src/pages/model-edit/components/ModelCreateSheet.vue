<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";

import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import * as modelService from "@/services/models";
import { toastController } from "@/services/uiFeedback";
import { useModelStore } from "@/store/modelStore";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import type { EditingModelData } from "../types";
import { billingScenesForCapabilities } from "../composables/modelRateCardState";
import type { ChannelType } from "@/services/types";

const props = defineProps<{ open: boolean; providerId: number | null; channelType?: ChannelType }>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  saved: [model: EditingModelData];
}>();
const { t } = useI18n();
const modelStore = useModelStore();
const isOpen = computed({
  get: () => props.open,
  set: (value: boolean) => emit("update:open", value),
});
const isSaving = ref(false);
const error = ref<string | null>(null);
const draft = ref<EditingModelData>(emptyDraft());

function emptyDraft(): EditingModelData {
  return {
    id: 0,
    revision: 0,
    provider_id: props.providerId ?? 0,
    public_name: "",
    upstream_model_name: "",
    capabilities: ["CONVERSATION"],
    default_image_tool_model_id: null,
    billing_profiles: [],
    is_enabled: true,
    direct_access_enabled: true,
    channel_operations: [],
  };
}

watch(
  () => props.open,
  (open) => {
    if (!open) return;
    draft.value = emptyDraft();
    error.value = null;
    void modelStore.fetchModels().catch(() => undefined);
  },
);

async function handleSave(): Promise<void> {
  if (isSaving.value) return;
  const name = draft.value.public_name.trim();
  const upstream = draft.value.upstream_model_name.trim() || name;
  if (!name) {
    toastController.warn(t("modelEditPage.alert.nameRequired"));
    return;
  }
  if (!props.providerId) {
    error.value = t("providerEditPage.alert.providerNotSavedForModel");
    return;
  }
  isSaving.value = true;
  error.value = null;
  try {
    const saved = await modelService.createModel({
      provider_id: props.providerId,
      public_name: name,
      upstream_model_name: upstream,
      capabilities: draft.value.capabilities,
      default_image_tool_model_id: draft.value.default_image_tool_model_id,
      is_enabled: draft.value.is_enabled,
      direct_access_enabled: draft.value.direct_access_enabled,
      billing_profiles: billingScenesForCapabilities(draft.value.capabilities).map(
        (scene) => ({ scene, mode: "FREE", rate_card_id: null }),
      ),
    });
    const projected: EditingModelData = {
      id: saved.id,
      revision: saved.revision,
      provider_id: saved.provider_id,
      public_name: saved.public_name,
      upstream_model_name: saved.upstream_model_name,
      capabilities: [...saved.capabilities],
      default_image_tool_model_id: saved.default_image_tool_model_id,
      billing_profiles: [...saved.billing_profiles],
      is_enabled: saved.is_enabled,
      direct_access_enabled: saved.direct_access_enabled,
      channel_operations: [...saved.channel_operations],
    };
    await modelStore.fetchModels();
    toastController.success(t("modelEditPage.alert.createSuccess"));
    emit("saved", projected);
    isOpen.value = false;
  } catch (caught) {
    const message = caught instanceof Error ? caught.message : t("common.unknownError");
    error.value = message;
    toastController.error(t("modelEditPage.alert.createFailed", { error: message }));
  } finally {
    isSaving.value = false;
  }
}
</script>

<template>
  <Drawer v-model:open="isOpen" direction="right">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("modelEditPage.createTitle") }}
        </DrawerTitle>
        <DrawerDescription class="text-sm leading-5 text-gray-500">
          {{ t("modelEditPage.createDescription") }}
        </DrawerDescription>
      </DrawerHeader>
      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
        <ModelBaseInfoForm v-model:editing-data="draft" :models="modelStore.models" :channel-type="channelType" />
        <div
          v-if="error"
          role="alert"
          class="mt-5 rounded-lg border border-red-200 bg-red-50 px-3.5 py-3 text-sm text-red-700"
        >
          {{ error }}
        </div>
      </div>
      <DrawerFooter class="border-t border-gray-100 sm:flex-row sm:justify-end">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" :disabled="isSaving" @click="isOpen = false">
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
