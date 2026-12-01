<template>
  <div class="app-page">
    <div class="app-page-shell">
      <PageHeader :title="pageTitle">
        <template #actions>
          <div class="flex flex-wrap items-center gap-2">
            <Button
              v-if="editingData?.id && returnLocation.name !== RouteName.ProviderDetail"
              variant="outline"
              as-child
            >
              <RouterLink :to="{ name: RouteName.ProviderDetail, params: { id: editingData.id } }">
                <Eye class="mr-1.5 h-4 w-4" />
                {{ $t("providerEditPage.viewDetail") }}
              </RouterLink>
            </Button>
            <Button variant="outline" @click="router.push(returnLocation)">
              <ArrowLeft class="mr-1.5 h-4 w-4" />
              {{ $t(returnLocation.name === RouteName.ProviderDetail ? "providerDetail.backToDetail" : "providerEditPage.buttonBackToList") }}
            </Button>
          </div>
        </template>
      </PageHeader>

      <div v-if="isLoading" class="space-y-4">
        <div class="flex flex-wrap gap-2">
          <Skeleton v-for="i in 4" :key="i" class="h-8 w-24 rounded-md" />
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-4">
          <Skeleton class="h-5 w-40" />
          <div class="grid gap-4 sm:grid-cols-2">
            <Skeleton v-for="i in 4" :key="i" class="h-10 w-full rounded-md" />
          </div>
        </div>
      </div>

      <div
        v-else-if="errorMsg"
        class="flex flex-col items-center justify-center rounded-xl border border-red-200 bg-red-50/70 py-16"
      >
        <AlertCircle class="mb-2 h-9 w-9 stroke-1 text-red-500" />
        <span class="text-sm font-medium text-red-600">{{ errorMsg }}</span>
      </div>

      <template v-else-if="editingData">
        <div class="space-y-4">
          <div
            v-if="editingData.id"
            class="flex flex-wrap items-center gap-2 rounded-xl border border-gray-200/80 bg-white px-4 py-3"
          >
            <Badge
              :class="editingData.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
              class="gap-1.5 font-medium"
            >
              <span
                class="h-1.5 w-1.5 shrink-0 rounded-full"
                :class="editingData.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
              />
              {{ $t(editingData.is_enabled ? "common.enabled" : "common.disabled") }}
            </Badge>
            <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
              {{ $t(`providerEditPage.channel.types.${editingData.channel_type}`) }}
            </Badge>
            <span class="rounded-md border border-gray-200/80 bg-gray-50/60 px-2 py-0.5 font-mono text-xs text-gray-600">
              {{ editingData.provider_key }}
            </span>
          </div>

          <Tabs v-model="activeTab">
            <TabsList class="h-auto w-full flex-wrap justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start">
              <TabsTrigger
                v-for="tab in providerEditTabs"
                :key="tab.id"
                :value="tab.id"
                :data-provider-edit-tab="tab.id"
                class="h-8 min-h-0 gap-1.5 rounded-md px-3 text-xs font-medium sm:h-7 sm:min-h-0"
              >
                <span>{{ $t(tab.labelKey) }}</span>
                <span
                  v-if="tab.count !== undefined"
                  class="rounded-full bg-gray-200/80 px-1.5 py-0.2 text-[10px] font-medium tabular-nums text-gray-700"
                >
                  {{ tab.count }}
                </span>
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
              :diagnostic-states="modelDiagnosticStates"
              :diagnostics-busy="quickDialogLoading || modelDiagnosticsBusy"
              @check-single="openModelQuick"
              @check-all="openAllModels"
              @advanced="openAdvanced"
            />
          </template>

          <template v-else-if="activeTab === 'credentials'">
            <ProviderCredentialList
              v-model:editingData="editingData"
              :diagnostic-states="credentialDiagnosticStates"
              :diagnostics-busy="quickDialogLoading || credentialDiagnosticsBusy"
              @check-single="openCredentialQuick"
              @check-all="openAllCredentials"
            />
          </template>

          <template v-else-if="activeTab === 'patch' && editingData.id">
            <div class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
              <ProviderRequestPatchPanel
                :provider-id="editingData.id"
                :channel-type="editingData.channel_type"
              />
            </div>
          </template>
        </div>

        <ProviderQuickDiagnosticDialog
          v-model:open="quickDialogOpen"
          :label="quickDialogLabel"
          :needs-reference-model="quickNeedsReferenceModel"
          :needs-host-model="quickNeedsHostModel"
          :reference-models="referenceModelOptions"
          :host-models="hostModelOptions"
          :reference-model-id="referenceModelId"
          :host-model-id="hostModelId"
          :preview="quickPreview"
          :loading="quickDialogLoading"
          :error="quickDialogError"
          @update:reference-model-id="referenceModelId = $event"
          @update:host-model-id="hostModelId = $event"
          @confirm="startQuickDiagnostic"
        />
        <ProviderDiagnosticDialog
          v-if="advancedModel && editingData.id && channelDefinition"
          v-model:open="advancedOpen"
          :provider-id="editingData.id"
          :model="advancedModel"
          :apis="channelDefinition.apis"
          :disabled-apis="editingData.channel_config.config.generation_api_policy.disabled_apis"
          :credential-form="channelDefinition.credential_form"
          :credentials="editingData.provider_credentials"
          :models="editingData.models"
          :controller="diagnostics"
        />
      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  ArrowLeft,
  AlertCircle,
  Eye,
} from "lucide-vue-next";

import { useProviderEdit } from "./composables/useProviderEdit";
import type { ProviderDraftChannel } from "./composables/useProviderCheck";
import { useProviderDiagnostics } from "./composables/useProviderDiagnostics";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import ProviderBaseInfoForm from "./components/ProviderBaseInfoForm.vue";
import ProviderModelList from "./components/ProviderModelList.vue";
import ProviderCredentialList from "./components/ProviderCredentialList.vue";
import { providerEditReturnLocation } from "@/pages/provider-detail/composables/providerNavigation";
import ProviderQuickDiagnosticDialog from "./components/ProviderQuickDiagnosticDialog.vue";
import ProviderDiagnosticDialog from "./components/ProviderDiagnosticDialog.vue";
import ProviderRequestPatchPanel from "./components/ProviderRequestPatchPanel.vue";

const { t: $t } = useI18n();
const router = useRouter();
const route = useRoute();
const returnLocation = computed(() => providerEditReturnLocation(route.params.id, route.query.from));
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
const providerEditTabs = computed<Array<{ id: ProviderEditTab; labelKey: string; count?: number }>>(() => [
  { id: "base" as const, labelKey: "providerEditPage.tabs.base" },
  {
    id: "models" as const,
    labelKey: "providerEditPage.tabs.models",
    count: editingData.value?.id ? editingData.value.models.length : undefined,
  },
  {
    id: "credentials" as const,
    labelKey: "providerEditPage.tabs.credentials",
    count: editingData.value?.id ? editingData.value.provider_credentials.length : undefined,
  },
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

const providerBalances = useProviderBalanceStore();
const { diagnostics, channelDefinition, advancedOpen, advancedModel, openAdvanced,
  modelDiagnosticStates, credentialDiagnosticStates, modelDiagnosticsBusy, credentialDiagnosticsBusy,
  quickDialogOpen, quickDialogLoading, quickDialogError, quickPreview,
  referenceModelId, hostModelId, referenceModelOptions, hostModelOptions,
  quickNeedsReferenceModel, quickNeedsHostModel, quickDialogLabel,
  openModelQuick, openCredentialQuick, openAllModels, openAllCredentials, startQuickDiagnostic,
} = useProviderDiagnostics(editingData, { onSettled: providerBalances.markStale });
</script>
