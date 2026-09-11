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
            <ProviderBaseInfoForm v-model:editingData="editingData" />
          </template>

          <template v-else-if="activeTab === 'sources'">
            <ProviderSourceList
              v-model:editingData="editingData"
              @check-source="handleSourceCheck"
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

        </div>

        <ProviderCheckDialog
          v-model:open="isCheckDialogOpen"
          :kind="checkDialogKind"
          :target-label="checkDialogTargetLabel"
          :source-options="checkDialogSourceOptions"
          :model-options="checkDialogModelOptions"
          :api-key-options="checkDialogApiKeyOptions"
          :source-value="checkDialogSourceValue"
          :model-value="checkDialogModelValue"
          :api-key-value="checkDialogApiKeyValue"
          @update:source-value="checkDialogSourceValue = $event"
          @update:model-value="checkDialogModelValue = $event"
          @update:api-key-value="checkDialogApiKeyValue = $event"
          @confirm="handleConfirmCheck"
        />

      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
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
import ProviderBaseInfoForm from "./components/ProviderBaseInfoForm.vue";
import ProviderSourceList from "./components/ProviderSourceList.vue";
import ProviderModelList from "./components/ProviderModelList.vue";
import ProviderCredentialList from "./components/ProviderCredentialList.vue";
import ProviderCheckDialog from "./components/ProviderCheckDialog.vue";

const { t: $t } = useI18n();
const router = useRouter();
const route = useRoute();
const {
  isLoading,
  errorMsg,
  editingData,
  pageTitle,
} = useProviderEdit();

type ProviderEditTab = "base" | "sources" | "models" | "credentials";
const routeTab = route.query.tab;
const activeTab = ref<ProviderEditTab>(
  routeTab === "sources" ||
    routeTab === "models" ||
    routeTab === "credentials"
    ? routeTab
    : "base",
);
const providerEditTabs = [
  { id: "base", labelKey: "providerEditPage.tabs.base" },
  { id: "sources", labelKey: "providerEditPage.tabs.sources" },
  { id: "models", labelKey: "providerEditPage.tabs.models" },
  { id: "credentials", labelKey: "providerEditPage.tabs.credentials" },
] as const;

watch(
  () => route.query.tab,
  (tab) => {
    if (
      tab === "sources" ||
      tab === "models" ||
      tab === "credentials" ||
      tab === "base"
    ) {
      activeTab.value = tab;
    }
  },
);

watch(
  [() => route.hash, () => editingData.value?.upstream_sources.length ?? 0],
  async ([hash, sourceCount]) => {
    const match = /^#cost-source-([1-9][0-9]*)$/.exec(hash);
    if (!match || sourceCount === 0) return;
    activeTab.value = "sources";
    await nextTick();
    const candidates = Array.from(
      document.querySelectorAll<HTMLElement>(`[data-cost-source-id="${match[1]}"]`),
    );
    const target = candidates.find((candidate) => candidate.offsetParent !== null) ?? candidates[0];
    target?.scrollIntoView({ block: "center" });
    target?.focus({ preventScroll: true });
  },
  { immediate: true },
);

const {
  isCheckDialogOpen,
  checkDialogKind,
  checkDialogTargetLabel,
  checkDialogSourceOptions,
  checkDialogModelOptions,
  checkDialogApiKeyOptions,
  checkDialogSourceValue,
  checkDialogModelValue,
  checkDialogApiKeyValue,
  handleCheck,
  handleSourceCheck,
  handleConfirmCheck,
} = useProviderCheck(editingData);
</script>
