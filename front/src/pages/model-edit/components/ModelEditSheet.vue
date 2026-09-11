<script setup lang="ts">
import { computed, ref, toRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import {
  Drawer,
  DrawerContent,
  DrawerHeader,
  DrawerTitle,
  DrawerFooter,
} from "@/components/ui/drawer";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { Loader2 } from "lucide-vue-next";
import ModelBaseInfoForm from "./ModelBaseInfoForm.vue";
import ModelBillingStatus from "@/pages/model/components/ModelBillingStatus.vue";
import ModelSourceConfigEditor from "@/components/model-source-config/ModelSourceConfigEditor.vue";
import ModelRequestPatchPanel from "./ModelRequestPatchPanel.vue";
import ModelRateCardPanel from "./ModelRateCardPanel.vue";
import ModelPricingAdjustmentDrawer from "./ModelPricingAdjustmentDrawer.vue";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import { useModelEdit } from "../composables/useModelEdit";
import type { EditingModelData } from "../types";

const props = defineProps<{
  open: boolean;
  modelId: number | null;
}>();

const emit = defineEmits<{
  "update:open": [value: boolean];
  "saved": [model: EditingModelData];
}>();

const isOpen = computed({
  get: () => props.open,
  set: (val) => emit("update:open", val),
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
  providerSources,
  sourceConfigSummary,
  sourceConfigDraft,
  isSourceConfigDirty,
  isSourceConfigSaving,
  sourceConfigError,
  sourceConfigExplain,
  sourceConfigMutation,
  currentProvider,
  fetchData,
  refreshRateCard,
  handleSaveModel,
  handleSaveSourceConfig,
  handleExplainSourceConfig,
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

const onSaveAndClose = async () => {
  const saved = await handleSaveModel();
  if (!saved || !editingData.value) return;

  // The footer is the aggregate Save action for this drawer. Persist the
  // independently editable Source Config before closing so its draft cannot
  // be replaced by fetchData() on the next open.
  const sourceConfigSaved = await handleSaveSourceConfig();
  if (!sourceConfigSaved || !editingData.value) return;

  emit("saved", {
    ...editingData.value,
    source_config: sourceConfigSummary.value ?? undefined,
    rate_card: modelDetail.value?.rate_card,
    billing_readiness: modelDetail.value?.billing_readiness,
  });
  isOpen.value = false;
};

const onSaveSourceConfig = async () => {
  const saved = await handleSaveSourceConfig();
  if (!saved || !editingData.value) return;

  emit("saved", {
    ...editingData.value,
    source_config: sourceConfigSummary.value ?? undefined,
    rate_card: modelDetail.value?.rate_card,
    billing_readiness: modelDetail.value?.billing_readiness,
  });
};
</script>

<template>
  <Drawer direction="right" v-model:open="isOpen">
    <DrawerContent class="flex flex-col p-0 outline-none">
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 sm:px-6">
        <DrawerTitle class="pr-8 text-base font-semibold text-gray-900 sm:text-lg">
          {{ t("modelEditPage.title") }}
        </DrawerTitle>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6">
        <div v-if="isLoading" class="flex items-center justify-center py-16">
          <Loader2 class="h-5 w-5 animate-spin text-gray-400 mr-2" />
          <span class="text-sm text-gray-500">{{ t("modelEditPage.loading") }}</span>
        </div>

        <div v-else-if="!modelDetail" class="flex flex-col items-center justify-center py-20">
          <div class="bg-destructive/10 text-destructive border border-destructive/20 rounded-lg p-6 text-center">
            <p class="text-sm font-medium">
              {{ t("modelEditPage.alert.loadDataFailed") }}
            </p>
            <Button class="mt-4" @click="fetchData">{{ t("common.retry") }}</Button>
          </div>
        </div>

        <div v-else-if="editingData">
          <Tabs v-model="activeTab">
            <TabsList class="w-full justify-start overflow-x-auto">
              <TabsTrigger value="basic">{{ t("common.basicInfo") }}</TabsTrigger>
              <TabsTrigger value="sources">{{ t("modelPage.table.sourceConfig") }}</TabsTrigger>
              <TabsTrigger value="billing">{{ t("modelPage.table.billing") }}</TabsTrigger>
              <TabsTrigger value="patch">{{ t("requestPatchVariant.manager.eyebrow") }}</TabsTrigger>
            </TabsList>

            <TabsContent value="basic" class="space-y-4 pt-3">
              <div class="flex flex-wrap items-center gap-2 border-b border-border pb-3 text-sm">
                <span class="text-muted-foreground">{{ t("modelEditPage.providerSummary.title") }}</span>
                <span class="font-medium">{{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}</span>
                <Badge :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'">
                  {{ currentProvider?.is_enabled ? t("common.enabled") : t("common.disabled") }}
                </Badge>
              </div>
              <ModelBaseInfoForm v-model:editingData="editingData" />
            </TabsContent>

            <TabsContent value="sources" class="pt-3">
              <ModelSourceConfigEditor
                v-model="sourceConfigDraft"
                :sources="providerSources"
                :summary="sourceConfigSummary"
                :explain="sourceConfigExplain"
                :dirty="isSourceConfigDirty"
                :saving="isSourceConfigSaving"
                :error="sourceConfigError"
                @save="onSaveSourceConfig"
                @explain="handleExplainSourceConfig"
              />
            </TabsContent>

            <TabsContent value="billing" class="space-y-4 pt-3">
              <div class="flex flex-col gap-3 border-b border-border pb-3 sm:flex-row sm:items-center sm:justify-between">
                <ModelBillingStatus
                  :billing-mode="modelDetail.model.billing_mode"
                  :readiness="modelDetail.billing_readiness"
                />
                <Button variant="outline" size="sm" @click="adjustmentOpen = true">
                  {{ t("modelEditPage.buttonViewPricingAdjustments") }}
                </Button>
              </div>
              <ModelRateCardPanel
                :model-id="editingData.id"
                :model-revision="editingData.revision"
                :model-kind="editingData.model_kind"
                :billing-mode="editingData.billing_mode"
                :rate-card="modelDetail.rate_card"
                @refresh="refreshRateCard"
              />
            </TabsContent>

            <TabsContent value="patch" class="pt-3">
              <ModelRequestPatchPanel
                :model-id="editingData.id"
                :provider-id="editingData.provider_id"
                :provider-name="currentProvider?.name"
                :provider-key="currentProvider?.provider_key"
                :sources="providerSources"
                :source-config="sourceConfigSummary"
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
          variant="default"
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

  <PublicNameImpactDialog
    :open="sourceConfigMutation.open.value"
    :title="sourceConfigMutation.intent.value?.title ?? ''"
    :description="sourceConfigMutation.intent.value?.description ?? ''"
    :confirm-label="sourceConfigMutation.intent.value?.confirmLabel ?? ''"
    :classification="sourceConfigMutation.intent.value?.classification"
    :preview="sourceConfigMutation.mutation.preview.value"
    :phase="sourceConfigMutation.mutation.phase.value"
    :error="sourceConfigMutation.mutation.error.value"
    :committed-runtime-failure="sourceConfigMutation.mutation.committedRuntimeFailure.value"
    :refresh-error="sourceConfigMutation.mutation.refreshError.value"
    @cancel="sourceConfigMutation.close"
    @confirm="sourceConfigMutation.confirm"
    @repreview="sourceConfigMutation.repreview"
  />

</template>
