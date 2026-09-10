<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";

import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { BadgePercent, Loader2 } from "lucide-vue-next";
import ModelBaseInfoForm from "./components/ModelBaseInfoForm.vue";
import ModelRequestPatchPanel from "./components/ModelRequestPatchPanel.vue";
import ModelRateCardPanel from "./components/ModelRateCardPanel.vue";
import ModelBillingStatus from "@/pages/model/components/ModelBillingStatus.vue";
import ModelSourceConfigEditor from "@/components/model-source-config/ModelSourceConfigEditor.vue";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import { useModelEdit } from "./composables/useModelEdit";
import { buildModelBillingReadinessView } from "@/pages/model/composables/modelBillingViewModel";

const { t } = useI18n();
const router = useRouter();
const {
  modelId,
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

const openPricingAdjustments = () => {
  if (!editingData.value?.id) return;
  void router.push({
    name: "PricingAdjustment",
    query: {
      model_id: String(editingData.value.id),
      page: "1",
      page_size: "20",
    },
  });
};

const billingReadinessView = computed(() =>
  modelDetail.value
    ? buildModelBillingReadinessView(modelDetail.value.billing_readiness)
    : null,
);

const openRateCardSetup = () => {
  document.getElementById("model-rate-card-panel")?.scrollIntoView({
    behavior: "smooth",
    block: "start",
  });
};
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell app-page-shell--narrow">
      <PageHeader :title="t('modelEditPage.title')" actions-class="sm:flex-col">
        <template #actions>
          <Button v-if="editingData?.id" variant="outline" @click="openPricingAdjustments">
            <BadgePercent class="h-4 w-4" />
            {{ t("modelEditPage.buttonViewPricingAdjustments") }}
          </Button>
          <Button variant="outline" @click="handleNavigateToModels">
            {{ t("modelEditPage.buttonBackToModels") }}
          </Button>
          <Button variant="ghost" @click="handleNavigateToProviders">
            {{ t("modelEditPage.buttonBackToProviders") }}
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
            {{ t("modelEditPage.alert.loadDataFailed", { modelId: modelId }) }}
          </p>
          <Button class="mt-4" @click="fetchData">{{ t("common.retry") }}</Button>
        </div>
      </div>

      <div v-else-if="editingData" class="space-y-6">
        <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
                {{ t("modelEditPage.providerSummary.title") }}
              </p>
              <h2 class="mt-1 text-base font-semibold text-gray-900">
                {{ currentProvider?.name || t("modelEditPage.providerSummary.unknown") }}
              </h2>
              <p class="mt-1 font-mono text-xs text-gray-500">
                {{ currentProvider?.provider_key || "/" }}
              </p>
            </div>
            <Badge
              :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'"
              class="w-fit font-mono text-[11px]"
            >
              {{
                currentProvider?.is_enabled
                  ? t("modelEditPage.providerSummary.enabled")
                  : t("modelEditPage.providerSummary.disabled")
              }}
            </Badge>
          </div>
        </section>

        <ModelBaseInfoForm
          v-model:editingData="editingData"
        />

        <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
          <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
            <div class="min-w-0">
              <h2 class="text-base font-semibold text-gray-900">
                {{ t("modelBilling.readinessTitle") }}
              </h2>
              <p class="mt-1 text-xs leading-5 text-gray-500">
                {{ t("modelBilling.serverOwnedHelp") }}
              </p>
              <ModelBillingStatus
                class="mt-3"
                :billing-mode="modelDetail.model.billing_mode"
                :readiness="modelDetail.billing_readiness"
                show-description
              />
            </div>
            <Button
              v-if="billingReadinessView?.needsRateCardAction"
              variant="outline"
              class="w-full sm:w-auto"
              @click="openRateCardSetup"
            >
              {{ t("modelBilling.openRateCard") }}
            </Button>
          </div>
        </section>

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

        <ModelRateCardPanel
          id="model-rate-card-panel"
          :model-id="editingData.id"
          :model-revision="editingData.revision"
          :model-kind="editingData.model_kind"
          :billing-mode="editingData.billing_mode"
          :rate-card="modelDetail.rate_card"
          @refresh="refreshRateCard"
        />

        <ModelRequestPatchPanel
          :model-id="editingData.id"
          :provider-id="editingData.provider_id"
          :provider-name="currentProvider?.name"
          :provider-key="currentProvider?.provider_key"
          :sources="providerSources"
          :source-config="sourceConfigSummary"
        />

        <div class="flex flex-col gap-2 border-t border-gray-100 pt-4 mt-2 sm:flex-row sm:justify-end">
          <Button
            variant="ghost"
            class="w-full text-gray-600 sm:w-auto"
            @click="handleNavigateToModels"
            >{{ t("modelEditPage.buttonBackToModels") }}</Button
          >
          <Button variant="default" class="w-full sm:w-auto" @click="handleSaveModel">{{
            t("common.save")
          }}</Button>
        </div>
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
    </div>
  </div>

</template>
