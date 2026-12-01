<script setup lang="ts">
import { computed, ref, toRef, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import { SlidersHorizontal, X } from "lucide-vue-next";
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
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import ModelRequestPatchPanel from "./ModelRequestPatchPanel.vue";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import ModelRateCardPanel from "./ModelRateCardPanel.vue";
import ModelPricingAdjustmentDrawer from "./ModelPricingAdjustmentDrawer.vue";
import { useModelEdit } from "../composables/useModelEdit";
import type { EditingModelData } from "../types";

const props = defineProps<{ open: boolean; modelId: number | null }>();
const emit = defineEmits<{
  "update:open": [value: boolean];
  saved: [model: EditingModelData];
}>();
const isDesktop = useMediaQuery("(min-width: 768px)");
const isOpen = computed({
  get: () => props.open,
  set: (value) => emit("update:open", value),
});
const modelIdRef = toRef(props, "modelId");
const { t } = useI18n();
const activeTab = ref("basic");
const adjustmentOpen = ref(false);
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
      adjustmentOpen.value = false;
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
  <Drawer v-model:open="isOpen" :direction="isDesktop ? 'right' : 'bottom'" :handle-only="true">
    <DrawerContent
      data-vaul-no-drag
      class="select-text! flex max-h-[92dvh] flex-col p-0 outline-none md:ml-auto md:h-full md:max-h-none md:w-full md:max-w-2xl md:rounded-none"
    >
      <DrawerHeader class="flex flex-row items-start justify-between gap-3 border-b border-gray-200/80 px-4 py-4 text-left sm:px-6">
        <div class="min-w-0 space-y-1.5">
          <DrawerTitle class="truncate font-mono text-base font-semibold text-gray-900">
            {{ editingData?.public_name || t("modelEditPage.title") }}
          </DrawerTitle>
          <div v-if="editingData" class="flex flex-wrap items-center gap-1.5 text-xs">
            <Badge
              :class="editingData.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
              class="gap-1.5 font-medium"
            >
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :class="editingData.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
              />
              {{ editingData.is_enabled ? t("common.enabled") : t("common.disabled") }}
            </Badge>
            <Badge v-if="currentProvider" variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
              {{ currentProvider.name }}
            </Badge>
          </div>
        </div>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          class="h-8 w-8 shrink-0 text-gray-500 hover:text-gray-900"
          :aria-label="t('common.close')"
          @click="isOpen = false"
        >
          <X class="h-4 w-4" />
        </Button>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="isLoading" class="space-y-4 py-2">
          <div class="flex gap-2">
            <Skeleton v-for="i in 3" :key="i" class="h-8 w-24 rounded-md" />
          </div>
          <div class="space-y-3">
            <Skeleton class="h-10 w-full rounded-md" />
            <Skeleton class="h-10 w-full rounded-md" />
            <div class="grid grid-cols-2 gap-2">
              <Skeleton v-for="i in 4" :key="i" class="h-16 w-full rounded-lg" />
            </div>
          </div>
        </div>
        <div v-else-if="!modelDetail" class="flex flex-col items-center justify-center rounded-xl border border-red-200 bg-red-50/70 py-14">
          <p class="text-sm text-red-700">{{ t("modelEditPage.alert.loadDataFailed") }}</p>
          <Button class="mt-3" variant="outline" size="sm" @click="fetchData">{{ t("common.retry") }}</Button>
        </div>
        <div v-else-if="editingData">
          <Tabs v-model="activeTab">
            <TabsList class="h-auto w-full flex-wrap justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start">
              <TabsTrigger value="basic" class="h-8 min-h-0 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0">
                {{ t("common.basicInfo") }}
              </TabsTrigger>
              <TabsTrigger value="billing" class="h-8 min-h-0 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0">
                {{ t("rateCard.modelBillingTitle") }}
              </TabsTrigger>
              <TabsTrigger value="patch" class="h-8 min-h-0 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0">
                {{ t("providerEditPage.tabs.patch") }}
              </TabsTrigger>
            </TabsList>
            <TabsContent value="basic" class="space-y-4 pt-4">
              <div class="flex flex-wrap items-center gap-2 rounded-lg border border-gray-200/80 bg-gray-50/60 px-3.5 py-2.5 text-sm">
                <span class="text-xs text-gray-500">{{ t("modelEditPage.providerSummary.title") }}</span>
                <span class="font-medium text-gray-900">{{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}</span>
                <Badge
                  :class="currentProvider?.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                  class="gap-1.5 text-[11px] font-medium"
                >
                  <span
                    class="h-1.5 w-1.5 shrink-0 rounded-full"
                    :class="currentProvider?.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                  />
                  {{ currentProvider?.is_enabled ? t("common.enabled") : t("common.disabled") }}
                </Badge>
              </div>
              <ModelBaseInfoForm v-model:editing-data="editingData" :models="modelStore.models" :channel-type="currentProvider?.channel_type" :provider-key="currentProvider?.provider_key ?? ''" />
            </TabsContent>
            <TabsContent value="billing" class="space-y-4 pt-4">
              <div class="flex justify-end">
                <Button variant="outline" size="sm" @click="adjustmentOpen = true">
                  <SlidersHorizontal class="mr-1.5 h-3.5 w-3.5" />
                  {{ t("modelEditPage.buttonViewPricingAdjustments") }}
                </Button>
              </div>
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

      <DrawerFooter class="border-t border-gray-200/80 px-4 py-3.5 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="outline" class="w-full sm:w-auto" @click="isOpen = false">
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

  <ModelPricingAdjustmentDrawer
    v-if="editingData"
    v-model:open="adjustmentOpen"
    :model-id="editingData.id"
    :model-name="editingData.public_name"
    :provider-name="currentProvider?.name"
  />
</template>
