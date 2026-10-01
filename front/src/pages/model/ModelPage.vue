<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { ArrowLeftRight, Loader2, Plus, Search } from "lucide-vue-next";

import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import ModelBatchDialog from "@/components/model/ModelBatchDialog.vue";
import ModelBatchSelectionBar from "@/components/model/ModelBatchSelectionBar.vue";
import { useModelBatchSelection } from "@/components/model/useModelBatchSelection";
import ModelCards from "./components/ModelCards.vue";
import ModelTable from "./components/ModelTable.vue";
import { useModelList } from "./composables/useModelList";
import { useI18n } from "vue-i18n";
import ModelEditSheet from "@/pages/model-edit/components/ModelEditSheet.vue";
import ModelCreateSheet from "@/pages/model-edit/components/ModelCreateSheet.vue";
import { useProviderStore } from "@/store/providerStore";
import { MODEL_CAPABILITIES } from "@/pages/model-edit/composables/modelCapabilities";
import type { ModelSummaryItem } from "@/services/types";
import { confirm } from "@/services/uiFeedback";
import ProviderQuickDiagnosticDialog from "@/pages/provider-edit/components/ProviderQuickDiagnosticDialog.vue";
import ProviderDiagnosticDialog from "@/pages/provider-edit/components/ProviderDiagnosticDialog.vue";
import { useLibraryModelDiagnostics } from "./composables/useLibraryModelDiagnostics";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const editorOpen = ref(false);
const editingModelId = ref<number | null>(null);
const creatorOpen = ref(false);
const providerStore = useProviderStore();
const createProviderId = ref("NONE");
const {
  controller: diagnostics,
  states: diagnosticStates,
  startQuick,
  quickDialogOpen,
  quickTarget,
  hostOptions,
  hostModelId,
  quickPreview,
  quickPreviewLoading,
  quickPreviewError,
  confirmQuick,
  advancedOpen,
  advancedSelection,
  openAdvanced,
} = useLibraryModelDiagnostics();

const {
  query,
  providerFilter,
  capabilityFilter,
  enabledFilter,
  providerOptions,
  logicalNamesByModelId,
  rateCardNameById,
  modelStore,
  modelPageState,
} = useModelList();

const batchPage = ref(1);
const batchPageSize = ref(50);
const batchFilterContext = computed(() => JSON.stringify([query.value, providerFilter.value, capabilityFilter.value, enabledFilter.value]));
const batchContext = computed(() => JSON.stringify([batchFilterContext.value, batchPage.value, batchPageSize.value]));
const shownModels = computed(() => modelPageState.value.filteredItems.slice((batchPage.value - 1) * batchPageSize.value, batchPage.value * batchPageSize.value));
const { selected: batchSelected, selectedModels: batchModels, all: batchAll, limit: batchLimit, open: batchOpen, toggle: batchToggle, selectPage: batchSelectPage } = useModelBatchSelection(shownModels, batchContext);
watch(batchFilterContext, () => { batchPage.value = 1; });
watch(() => modelPageState.value.filteredItems.length, (count) => { batchPage.value = Math.min(batchPage.value, Math.max(1, Math.ceil(count / batchPageSize.value))); });

void providerStore.fetchProviders().catch(() => undefined);

const openModel = (id: number) => {
  void router.push({ name: RouteName.Model, query: { ...route.query, edit: String(id) } });
};

const beforeUnload = (event: BeforeUnloadEvent) => {
  if (!diagnostics.isRunning.value) return;
  event.preventDefault();
  event.returnValue = "";
};
window.addEventListener("beforeunload", beforeUnload);
onBeforeUnmount(() => window.removeEventListener("beforeunload", beforeUnload));
onBeforeRouteLeave(async () => {
  if (!diagnostics.isRunning.value) return true;
  return confirm({
    title: t("providerEditPage.diagnostics.closeConfirmTitle"),
    description: t("providerEditPage.diagnostics.closeConfirmDescription"),
  });
});

watch(
  () => route.query.edit,
  (value) => {
    const id = typeof value === "string" && /^\d+$/.test(value) ? Number(value) : null;
    editingModelId.value = id;
    editorOpen.value = id !== null;
  },
  { immediate: true },
);

watch(editorOpen, (open) => {
  if (open || route.query.edit === undefined) return;
  const query = { ...route.query };
  delete query.edit;
  void router.replace({ name: RouteName.Model, query });
});

</script>

<template>
  <CrudPageLayout
    :title="$t('modelPage.title')"
    :loading="modelStore.loading"
    :error="modelStore.error"
    :empty="modelPageState.isPageEmpty"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill space-y-4"
  >
    <template #navigation>
      <CatalogViewTabs model-value="models" />
    </template>
    <template #actions>
      <div class="flex w-full gap-2 sm:w-auto">
        <Select v-model="createProviderId">
          <SelectTrigger class="min-w-44 flex-1 sm:flex-none"><SelectValue :placeholder="t('modelPage.filters.provider')" /></SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem value="NONE">{{ t('modelPage.selectProvider') }}</SelectItem>
            <SelectItem v-for="provider in providerStore.providers" :key="provider.id" :value="String(provider.id)">{{ provider.name }}</SelectItem>
          </SelectGroup></SelectContent>
        </Select>
        <Button variant="outline" :disabled="createProviderId === 'NONE'" @click="creatorOpen = true">
          <Plus class="mr-1.5 h-4 w-4" />{{ t('modelPage.create') }}
        </Button>
      </div>
    </template>

    <template #loading>
      <div class="flex items-center justify-center py-16 text-gray-400">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        <span class="text-sm">{{ $t("modelPage.loading") }}</span>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-600">
        {{ pageError }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center py-20 text-gray-500">
        <ArrowLeftRight class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("modelPage.noData") }}</p>
      </div>
    </template>

    <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
      <Input
        v-model="query"
        :placeholder="$t('modelPage.searchPlaceholder')"
        class="sm:col-span-2 xl:col-span-1"
      />
      <div class="flex flex-col gap-1">
        <Label class="sr-only">{{ t("modelPage.filters.provider") }}</Label>
        <Select v-model="providerFilter">
          <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.provider')" /></SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
            <SelectItem v-for="option in providerOptions" :key="option.value" :value="option.value">{{ option.label }}</SelectItem>
          </SelectGroup></SelectContent>
        </Select>
      </div>
      <Select v-model="capabilityFilter">
        <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.capability')" /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
          <SelectItem v-for="capability in MODEL_CAPABILITIES" :key="capability" :value="capability">{{ t(`modelCapabilities.items.${capability}.label`) }}</SelectItem>
        </SelectGroup></SelectContent>
      </Select>
      <Select v-model="enabledFilter">
        <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.enabled')" /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
          <SelectItem value="ENABLED">{{ t("common.enabled") }}</SelectItem>
          <SelectItem value="DISABLED">{{ t("common.disabled") }}</SelectItem>
        </SelectGroup></SelectContent>
      </Select>
    </div>

    <template v-if="!modelStore.loading && !modelStore.error && !modelPageState.isPageEmpty">
      <div
        v-if="modelPageState.isSearchEmpty"
        class="flex flex-col items-center justify-center rounded-xl border border-gray-200 bg-white py-16 text-center text-gray-500"
      >
        <Search class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("modelPage.noSearchResults") }}</p>
      </div>

      <template v-else>
        <ModelBatchSelectionBar v-model:page="batchPage" v-model:page-size="batchPageSize" :selected="batchSelected.size" :all="batchAll" :total="modelPageState.filteredItems.length" :limit="batchLimit" prefix="model-library" @select-page="batchSelectPage" @open="batchOpen=true" />
        <ModelCards
          class="md:hidden"
          :models="shownModels"
          :selected-ids="batchSelected"
          @toggle="batchToggle"
          :logical-names-by-model-id="logicalNamesByModelId"
          :rate-card-name-by-id="rateCardNameById"
          :diagnostic-states="diagnosticStates"
          @open="openModel"
          @quick="startQuick"
          @advanced="openAdvanced"
        />
        <ModelTable
          class="hidden md:block"
          :models="shownModels"
          :selected-ids="batchSelected"
          @toggle="batchToggle"
          :logical-names-by-model-id="logicalNamesByModelId"
          :rate-card-name-by-id="rateCardNameById"
          :diagnostic-states="diagnosticStates"
          @open="openModel"
          @quick="startQuick"
          @advanced="openAdvanced"
        />
      </template>
    </template>
  </CrudPageLayout>

  <ModelBatchDialog v-model:open="batchOpen" :models="batchModels" :context-key="batchContext" />
  <ModelEditSheet v-model:open="editorOpen" :model-id="editingModelId" />
  <ModelCreateSheet
    v-model:open="creatorOpen"
    :provider-id="createProviderId === 'NONE' ? null : Number(createProviderId)"
    :provider-key="providerStore.getProviderById(createProviderId)?.provider_key ?? ''"
    :channel-type="providerStore.getProviderById(createProviderId)?.channel_type"
  />
  <ProviderQuickDiagnosticDialog
    v-if="quickTarget"
    v-model:open="quickDialogOpen"
    :label="quickTarget.public_name"
    :needs-reference-model="false"
    :needs-host-model="true"
    :reference-models="[]"
    :host-models="hostOptions"
    :reference-model-id="null"
    :host-model-id="hostModelId"
    :preview="quickPreview"
    :loading="quickPreviewLoading"
    :error="quickPreviewError"
    @update:host-model-id="hostModelId = $event"
    @confirm="confirmQuick"
  />
  <ProviderDiagnosticDialog
    v-if="advancedSelection"
    v-model:open="advancedOpen"
    :provider-id="advancedSelection.providerId"
    :model="advancedSelection.model"
    :models="advancedSelection.models"
    :credentials="advancedSelection.credentials"
    :apis="advancedSelection.apis"
    :disabled-apis="advancedSelection.disabledApis"
    :credential-form="advancedSelection.credentialForm"
    :controller="diagnostics"
  />
</template>
