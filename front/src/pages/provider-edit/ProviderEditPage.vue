<template>
  <div class="app-page">
    <div class="app-page-shell">
      <PageHeader :title="pageTitle">
        <template #actions>
          <Button variant="outline" @click="router.push('/provider')">
            <ArrowLeft class="h-4 w-4 mr-1.5" />
            {{ $t("providerEditPage.buttonBackToList") }}
          </Button>
        </template>
      </PageHeader>

      <div v-if="isLoading" class="flex items-center justify-center py-16">
        <Loader2 class="h-5 w-5 animate-spin text-gray-400 mr-2" />
        <span class="text-sm font-medium text-gray-500">{{
          $t("providerEditPage.loadingData")
        }}</span>
      </div>

      <div
        v-else-if="errorMsg"
        class="flex flex-col items-center justify-center py-20"
      >
        <AlertCircle class="h-10 w-10 stroke-1 text-red-500 mb-2" />
        <span class="text-sm font-medium text-red-500">{{ errorMsg }}</span>
      </div>

      <template v-else-if="editingData">
        <div class="space-y-5 sm:space-y-6">
          <Tabs v-model="activeTab">
            <TabsList class="w-full justify-start overflow-x-auto">
              <TabsTrigger v-for="tab in providerEditTabs" :key="tab.id" :value="tab.id">
                {{ $t(tab.labelKey) }}
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <template v-if="activeTab === 'base'">
            <ProviderBaseInfoForm
              v-model:editingData="editingData"
              @draft-channel-change="draftChannel = $event"
            />
          </template>

          <template v-else-if="activeTab === 'models'">
            <ProviderModelList
              v-model:editingData="editingData"
              @check-single="(index) => handleCheck('model', index)"
            />
          </template>

          <template v-else-if="activeTab === 'credentials'">
            <ProviderCredentialList
              v-model:editingData="editingData"
              @check-single="(index) => handleCheck('apiKey', index)"
            />
          </template>

          <template v-else-if="activeTab === 'patch' && editingData.id">
            <ProviderRequestPatchPanel
              :provider-id="editingData.id"
              :channel-type="editingData.channel_type"
            />
          </template>

        </div>

        <ProviderCheckDialog
          v-model:open="isCheckDialogOpen"
          :kind="checkDialogKind"
          :target-label="checkDialogTargetLabel"
          :model-options="checkDialogModelOptions"
          :api-key-options="checkDialogApiKeyOptions"
          :model-value="checkDialogModelValue"
          :api-key-value="checkDialogApiKeyValue"
          @update:model-value="checkDialogModelValue = $event"
          @update:api-key-value="checkDialogApiKeyValue = $event"
          @confirm="handleConfirmCheck"
        />

      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  ArrowLeft,
  Loader2,
  AlertCircle,
} from "lucide-vue-next";

import { useProviderEdit } from "./composables/useProviderEdit";
import { useProviderCheck } from "./composables/useProviderCheck";
import type { ProviderDraftChannel } from "./composables/useProviderCheck";
import ProviderBaseInfoForm from "./components/ProviderBaseInfoForm.vue";
import ProviderModelList from "./components/ProviderModelList.vue";
import ProviderCredentialList from "./components/ProviderCredentialList.vue";
import ProviderCheckDialog from "./components/ProviderCheckDialog.vue";
import ProviderRequestPatchPanel from "./components/ProviderRequestPatchPanel.vue";

const { t: $t } = useI18n();
const router = useRouter();
const route = useRoute();
const {
  isLoading,
  errorMsg,
  editingData,
  pageTitle,
} = useProviderEdit();

type ProviderEditTab = "base" | "models" | "credentials" | "patch";
const routeTab = route.query.tab;
const activeTab = ref<ProviderEditTab>(
  routeTab === "models" ||
    routeTab === "credentials" ||
    routeTab === "patch"
    ? routeTab
    : "base",
);
const providerEditTabs = computed(() => [
  { id: "base" as const, labelKey: "providerEditPage.tabs.base" },
  { id: "models" as const, labelKey: "providerEditPage.tabs.models" },
  { id: "credentials" as const, labelKey: "providerEditPage.tabs.credentials" },
  ...(editingData.value?.id
    ? [{ id: "patch" as const, labelKey: "providerEditPage.tabs.patch" }]
    : []),
]);

watch(
  () => route.query.tab,
  (tab) => {
    if (
      tab === "models" ||
      tab === "credentials" ||
      tab === "patch" ||
      tab === "base"
    ) {
      activeTab.value = tab;
    }
  },
);

const draftChannel = ref<ProviderDraftChannel | null>(null);

const {
  isCheckDialogOpen,
  checkDialogKind,
  checkDialogTargetLabel,
  checkDialogModelOptions,
  checkDialogApiKeyOptions,
  checkDialogModelValue,
  checkDialogApiKeyValue,
  handleCheck,
  handleConfirmCheck,
} = useProviderCheck(editingData, draftChannel);
</script>
