<script setup lang="ts">
import { computed, ref, toRef, watch } from "vue";
import { Loader2 } from "lucide-vue-next";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import ModelRequestPatchPanel from "./ModelRequestPatchPanel.vue";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import ModelRateCardPanel from "./ModelRateCardPanel.vue";
import { useModelEdit } from "../composables/useModelEdit";
import type { EditingModelData } from "../types";

const props = defineProps<{ open: boolean; modelId: number | null }>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  saved: [model: EditingModelData];
}>();
const isOpen = computed({
  get: () => props.open,
  set: (value) => emit("update:open", value),
});
const modelIdRef = toRef(props, "modelId");
const { t } = useI18n();
const activeTab = ref("basic");
const {
  isLoading,
  isSaving,
  modelDetail,
  editingData,
  currentProvider,
  modelStore,
  fetchData,
  refreshRateCard,
  handleSaveModel,
} = useModelEdit(modelIdRef, false);

watch(
  [() => props.open, () => props.modelId],
  ([open, modelId]) => {
    if (open && modelId !== null) {
      activeTab.value = "basic";
      void fetchData();
    }
  },
  { immediate: true },
);

async function onSaveAndClose(): Promise<void> {
  const saved = await handleSaveModel();
  if (!saved || !editingData.value) return;
  emit("saved", { ...editingData.value });
  isOpen.value = false;
}
</script>

<template>
  <Drawer v-model:open="isOpen" direction="right">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("modelEditPage.title") }}
        </DrawerTitle>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="isLoading" class="flex items-center justify-center py-16">
          <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
          <span class="text-sm text-gray-500">{{ t("modelEditPage.loading") }}</span>
        </div>
        <div v-else-if="!modelDetail" class="flex flex-col items-center justify-center py-20">
          <p class="text-sm text-red-700">{{ t("modelEditPage.alert.loadDataFailed") }}</p>
          <Button class="mt-4" variant="outline" @click="fetchData">{{ t("common.retry") }}</Button>
        </div>
        <div v-else-if="editingData">
          <Tabs v-model="activeTab">
            <TabsList class="w-full justify-start overflow-x-auto">
              <TabsTrigger value="basic">{{ t("common.basicInfo") }}</TabsTrigger>
              <TabsTrigger value="billing">{{ t("rateCardV2.modelBillingTitle") }}</TabsTrigger>
              <TabsTrigger value="patch">{{ t("providerEditPage.tabs.patch") }}</TabsTrigger>
            </TabsList>
            <TabsContent value="basic" class="space-y-4 pt-4">
              <div class="flex flex-wrap items-center gap-2 border-b border-gray-100 pb-3 text-sm">
                <span class="text-gray-500">{{ t("modelEditPage.providerSummary.title") }}</span>
                <span class="font-medium">{{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}</span>
                <Badge :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'">
                  {{ currentProvider?.is_enabled ? t("common.enabled") : t("common.disabled") }}
                </Badge>
              </div>
              <ModelBaseInfoForm v-model:editing-data="editingData" :models="modelStore.models" :channel-type="currentProvider?.channel_type" :provider-key="currentProvider?.provider_key ?? ''" />
            </TabsContent>
            <TabsContent value="billing" class="pt-4">
              <ModelRateCardPanel
                :model-id="editingData.id"
                :model-revision="editingData.revision"
                :capabilities="editingData.capabilities"
                :billing-profiles="editingData.billing_profiles"
                @refresh="refreshRateCard"
              />
            </TabsContent>
            <TabsContent value="patch" class="pt-4">
              <ModelRequestPatchPanel
                v-if="currentProvider"
                :provider-id="editingData.provider_id"
                :model-id="editingData.id"
                :channel-type="currentProvider.channel_type"
              />
            </TabsContent>
          </Tabs>
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-4 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="ghost" class="w-full text-gray-600 sm:w-auto" @click="isOpen = false">
          {{ t("common.cancel") }}
        </Button>
        <Button
          v-if="activeTab !== 'billing'"
          class="w-full sm:w-auto"
          :disabled="!editingData || isSaving"
          @click="onSaveAndClose"
        >
          {{ isSaving ? t("common.saving") : t("common.save") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
