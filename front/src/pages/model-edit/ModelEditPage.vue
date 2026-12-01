<script setup lang="ts">
import { ArrowLeft, SlidersHorizontal } from "lucide-vue-next";
import { ref } from "vue";
import { useI18n } from "vue-i18n";

import PageHeader from "@/components/PageHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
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
      <PageHeader :title="editingData?.public_name || t('modelEditPage.title')">
        <template #actions>
          <div class="flex flex-wrap items-center gap-2">
            <Button variant="outline" @click="handleNavigateToModels">
              <ArrowLeft class="mr-1.5 h-4 w-4" />
              {{ t("modelEditPage.buttonBackToModels") }}
            </Button>
            <Button v-if="editingData" @click="handleSaveModel">{{
              t("common.save")
            }}</Button>
          </div>
        </template>
      </PageHeader>
      <div v-if="isLoading" class="space-y-4">
        <div class="flex gap-2">
          <Skeleton class="h-8 w-24 rounded-md" />
          <Skeleton class="h-8 w-24 rounded-md" />
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-4">
          <Skeleton class="h-5 w-40" />
          <Skeleton class="h-10 w-full rounded-md" />
          <Skeleton class="h-10 w-full rounded-md" />
        </div>
      </div>
      <div
        v-else-if="!modelDetail"
        class="flex flex-col items-center justify-center rounded-xl border border-red-200 bg-red-50/70 py-16"
      >
        <p class="text-sm text-red-700">
          {{ t("modelEditPage.alert.loadDataFailed") }}
        </p>
        <Button class="mt-4" variant="outline" size="sm" @click="fetchData">{{
          t("common.retry")
        }}</Button>
      </div>
      <div v-else-if="editingData">
        <Tabs default-value="basic">
          <TabsList class="h-auto w-full flex-wrap justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start">
            <TabsTrigger value="basic" class="h-8 min-h-0 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0">{{ t("common.basicInfo") }}</TabsTrigger>
            <TabsTrigger value="patch" class="h-8 min-h-0 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0">{{
              t("providerEditPage.tabs.patch")
            }}</TabsTrigger>
          </TabsList>
          <TabsContent value="basic" class="space-y-4 pt-4">
            <div
              class="flex flex-wrap items-center gap-2 rounded-xl border border-gray-200/80 bg-white px-4 py-3 text-sm"
            >
              <span class="text-xs text-gray-500">{{
                t("modelEditPage.providerSummary.title")
              }}</span>
              <Button
                variant="link"
                class="h-auto p-0 font-semibold text-gray-900 sm:h-auto"
                @click="handleNavigateToProviders"
              >
                {{
                  currentProvider?.name ||
                  t("modelEditPage.providerSummary.unknown")
                }}
              </Button>
              <Badge
                :class="currentProvider?.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                class="gap-1.5 text-[11px] font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="currentProvider?.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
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
                <SlidersHorizontal class="mr-1.5 h-3.5 w-3.5" />{{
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
            <div class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
              <ModelRequestPatchPanel
                v-if="currentProvider"
                :provider-id="editingData.provider_id"
                :model-id="editingData.id"
                :channel-type="currentProvider.channel_type"
              />
            </div>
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
