<script setup lang="ts">
import { Loader2, SlidersHorizontal } from "lucide-vue-next";
import { ref } from "vue";
import { useI18n } from "vue-i18n";

import PageHeader from "@/components/PageHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import ModelBaseInfoForm from "./components/ModelBaseInfoForm.vue";
import ModelRateCardPanel from "./components/ModelRateCardPanel.vue";
import ModelRequestPatchPanel from "./components/ModelRequestPatchPanel.vue";
import ModelPricingAdjustmentDrawer from "./components/ModelPricingAdjustmentDrawer.vue";
import { useModelEdit } from "./composables/useModelEdit";

const { t } = useI18n();
const adjustmentOpen = ref(false);
const {
  isLoading,
  modelDetail,
  editingData,
  currentProvider,
  modelStore,
  fetchData,
  handleSaveModel,
  handleNavigateToModels,
  handleNavigateToProviders,
} = useModelEdit();
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell app-page-shell--narrow">
      <PageHeader :title="t('modelEditPage.title')">
        <template #actions>
          <Button variant="outline" @click="handleNavigateToModels">{{
            t("modelEditPage.buttonBackToModels")
          }}</Button>
          <Button v-if="editingData" @click="handleSaveModel">{{
            t("common.save")
          }}</Button>
        </template>
      </PageHeader>
      <div v-if="isLoading" class="flex items-center justify-center py-16">
        <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
        <span class="text-sm text-gray-500">{{
          t("modelEditPage.loading")
        }}</span>
      </div>
      <div
        v-else-if="!modelDetail"
        class="flex flex-col items-center justify-center py-20"
      >
        <p class="text-sm text-red-700">
          {{ t("modelEditPage.alert.loadDataFailed") }}
        </p>
        <Button class="mt-4" variant="outline" @click="fetchData">{{
          t("common.retry")
        }}</Button>
      </div>
      <div v-else-if="editingData">
        <Tabs default-value="basic">
          <TabsList class="w-full justify-start overflow-x-auto">
            <TabsTrigger value="basic">{{ t("common.basicInfo") }}</TabsTrigger>
            <TabsTrigger value="patch">{{
              t("providerEditPage.tabs.patch")
            }}</TabsTrigger>
          </TabsList>
          <TabsContent value="basic" class="space-y-4 pt-4">
            <div
              class="flex items-center gap-2 border-b border-gray-100 pb-3 text-sm"
            >
              <span class="text-gray-500">{{
                t("modelEditPage.providerSummary.title")
              }}</span>
              <Button
                variant="link"
                class="h-auto p-0"
                @click="handleNavigateToProviders"
              >
                {{
                  currentProvider?.name ||
                  t("modelEditPage.providerSummary.unknown")
                }}
              </Button>
              <Badge
                :variant="currentProvider?.is_enabled ? 'secondary' : 'outline'"
              >
                {{
                  currentProvider?.is_enabled
                    ? t("common.enabled")
                    : t("common.disabled")
                }}
              </Badge>
              <Button
                class="ml-auto"
                variant="outline"
                size="sm"
                @click="adjustmentOpen = true"
              >
                <SlidersHorizontal class="mr-1.5 h-4 w-4" />{{
                  t("modelEditPage.buttonViewPricingAdjustments")
                }}
              </Button>
            </div>
            <ModelBaseInfoForm
              v-model:editing-data="editingData"
              :models="modelStore.models"
              :channel-type="currentProvider?.channel_type"
              :provider-key="currentProvider?.provider_key ?? ''"
            />
            <ModelRateCardPanel
              :model-id="editingData.id"
              :model-revision="editingData.revision"
              :capabilities="editingData.capabilities"
              :billing-profiles="editingData.billing_profiles"
              @refresh="fetchData"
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
