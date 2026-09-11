<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";

import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Loader2 } from "lucide-vue-next";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import ModelBaseInfoForm from "./components/ModelBaseInfoForm.vue";
import ModelRequestPatchPanel from "./components/ModelRequestPatchPanel.vue";
import ModelRateCardPanel from "./components/ModelRateCardPanel.vue";
import ModelBillingStatus from "@/pages/model/components/ModelBillingStatus.vue";
import ModelSourceConfigEditor from "@/components/model-source-config/ModelSourceConfigEditor.vue";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import ModelPricingAdjustmentDrawer from "./components/ModelPricingAdjustmentDrawer.vue";
import { useModelEdit } from "./composables/useModelEdit";

const { t } = useI18n();
const adjustmentOpen = ref(false);
const {
  isLoading,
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
  handleNavigateToModels,
  handleNavigateToProviders,
} = useModelEdit();

</script>

<template>
  <div class="app-page">
    <div class="app-page-shell app-page-shell--narrow">
      <PageHeader :title="t('modelEditPage.title')">
        <template #actions>
          <Button variant="outline" @click="handleNavigateToModels">
            {{ t("modelEditPage.buttonBackToModels") }}
          </Button>
          <Button v-if="editingData" @click="handleSaveModel">
            {{ t("common.save") }}
          </Button>
        </template>
      </PageHeader>

      <div v-if="isLoading" class="flex items-center justify-center py-16">
        <Loader2 class="h-5 w-5 animate-spin text-gray-400 mr-2" />
        <span class="text-sm text-gray-500">{{
          t("modelEditPage.loading")
        }}</span>
      </div>

      <div
        v-else-if="!modelDetail"
        class="flex flex-col items-center justify-center py-20"
      >
        <div
          class="bg-destructive/10 text-destructive border border-destructive/20 rounded-lg p-6 text-center"
        >
          <p class="text-sm font-medium">
            {{ t("modelEditPage.alert.loadDataFailed") }}
          </p>
          <Button class="mt-4" @click="fetchData">{{ t("common.retry") }}</Button>
        </div>
      </div>

      <div v-else-if="editingData" class="flex flex-col gap-5">
        <Tabs default-value="basic">
          <TabsList class="w-full justify-start overflow-x-auto">
            <TabsTrigger value="basic">{{ t("common.basicInfo") }}</TabsTrigger>
            <TabsTrigger value="sources">{{ t("modelPage.table.sourceConfig") }}</TabsTrigger>
            <TabsTrigger value="billing">{{ t("modelPage.table.billing") }}</TabsTrigger>
            <TabsTrigger value="patch">{{ t("requestPatchVariant.manager.eyebrow") }}</TabsTrigger>
          </TabsList>

          <TabsContent value="basic" class="flex flex-col gap-4 pt-2">
            <div class="flex items-center gap-2 text-sm">
              <span class="text-muted-foreground">{{ t("modelEditPage.providerSummary.title") }}</span>
              <Button variant="link" class="h-auto p-0" @click="handleNavigateToProviders">
                {{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}
              </Button>
              <Badge :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'">
                {{ currentProvider?.is_enabled ? t("common.enabled") : t("common.disabled") }}
              </Badge>
            </div>
            <ModelBaseInfoForm v-model:editingData="editingData" />
          </TabsContent>

          <TabsContent value="sources" class="pt-2">
            <ModelSourceConfigEditor
              v-model="sourceConfigDraft"
              :sources="providerSources"
              :summary="sourceConfigSummary"
              :explain="sourceConfigExplain"
              :dirty="isSourceConfigDirty"
              :saving="isSourceConfigSaving"
              :error="sourceConfigError"
              @save="handleSaveSourceConfig"
              @explain="handleExplainSourceConfig"
            />
          </TabsContent>

          <TabsContent value="billing" class="flex flex-col gap-4 pt-2">
            <div class="flex items-center justify-between gap-3 border-b border-border pb-3">
              <ModelBillingStatus :billing-mode="modelDetail.model.billing_mode" :readiness="modelDetail.billing_readiness" />
              <Button variant="outline" @click="adjustmentOpen = true">{{ t("modelEditPage.buttonViewPricingAdjustments") }}</Button>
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

          <TabsContent value="patch" class="pt-2">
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
      <ModelPricingAdjustmentDrawer
        v-if="editingData"
        v-model:open="adjustmentOpen"
        :model-id="editingData.id"
        :model-name="editingData.public_name"
        :provider-name="currentProvider?.name"
      />
    </div>
  </div>

</template>
