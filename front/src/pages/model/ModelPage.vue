<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { ArrowLeftRight, Plus, RotateCcw, Search, X } from "lucide-vue-next";

import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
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

const isInitialLoading = computed(() => modelStore.loading && !modelStore.models.length);

const hasActiveFilters = computed(
  () =>
    query.value.trim().length > 0 ||
    providerFilter.value !== "ALL" ||
    capabilityFilter.value !== "ALL" ||
    enabledFilter.value !== "ALL",
);

const defaultCreateProviderId = computed(() =>
  providerFilter.value !== "ALL" && /^\d+$/.test(providerFilter.value)
    ? Number(providerFilter.value)
    : null,
);

const resetFilters = () => {
  query.value = "";
  providerFilter.value = "ALL";
  capabilityFilter.value = "ALL";
  enabledFilter.value = "ALL";
};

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
    :loading="isInitialLoading"
    :error="modelStore.error"
    :empty="!isInitialLoading && modelPageState.isPageEmpty"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <CatalogViewTabs model-value="models">
        <template #actions>
          <Button
            variant="default"
            class="w-full sm:w-auto"
            @click="creatorOpen = true"
          >
            <Plus class="h-4 w-4" />
            {{ t("modelPage.create") }}
          </Button>
        </template>
      </CatalogViewTabs>
    </template>

    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-7 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton class="h-3.5 w-10" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="ml-auto h-3.5 w-16" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 6" :key="i" class="grid grid-cols-7 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-4 rounded" />
            <div class="space-y-1.5">
              <Skeleton class="h-4 w-32" />
              <Skeleton class="h-3 w-20" />
            </div>
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="h-5 w-20 rounded-md" />
            <Skeleton class="h-5 w-20 rounded-md" />
            <Skeleton class="h-5 w-24 rounded-md" />
            <Skeleton class="ml-auto h-7 w-20" />
          </div>
        </div>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-600">
        {{ pageError }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-gray-500">
        <ArrowLeftRight class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("modelPage.noData") }}</p>
      </div>
    </template>

    <div
      v-if="!modelPageState.isPageEmpty"
      class="rounded-xl border border-gray-200/80 bg-white p-3"
    >
      <div class="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-[minmax(0,1.4fr)_repeat(3,minmax(0,1fr))]">
        <div class="relative sm:col-span-2 lg:col-span-1">
          <Search class="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-gray-400" />
          <Input
            v-model="query"
            :placeholder="$t('modelPage.searchPlaceholder')"
            class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
          />
          <Button
            v-if="query"
            type="button"
            variant="ghost"
            size="icon-sm"
            class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
            :aria-label="$t('common.clear')"
            @click="query = ''"
          >
            <X class="h-3.5 w-3.5" />
          </Button>
        </div>
        <div class="flex flex-col gap-1">
          <Label class="sr-only">{{ t("modelPage.filters.provider") }}</Label>
          <Select v-model="providerFilter">
            <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm"><SelectValue :placeholder="t('modelPage.filters.provider')" /></SelectTrigger>
            <SelectContent><SelectGroup>
              <SelectItem value="ALL">{{ t("modelPage.filters.allProviders") }}</SelectItem>
              <SelectItem v-for="option in providerOptions" :key="option.value" :value="option.value">{{ option.label }}</SelectItem>
            </SelectGroup></SelectContent>
          </Select>
        </div>
        <Select v-model="capabilityFilter">
          <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm"><SelectValue :placeholder="t('modelPage.filters.capability')" /></SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem value="ALL">{{ t("modelPage.filters.allCapabilities") }}</SelectItem>
            <SelectItem v-for="capability in MODEL_CAPABILITIES" :key="capability" :value="capability">{{ t(`modelCapabilities.items.${capability}.label`) }}</SelectItem>
          </SelectGroup></SelectContent>
        </Select>
        <Select v-model="enabledFilter">
          <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm"><SelectValue :placeholder="t('modelPage.filters.enabled')" /></SelectTrigger>
          <SelectContent><SelectGroup>
            <SelectItem value="ALL">{{ t("modelPage.filters.allStatuses") }}</SelectItem>
            <SelectItem value="ENABLED">{{ t("common.enabled") }}</SelectItem>
            <SelectItem value="DISABLED">{{ t("common.disabled") }}</SelectItem>
          </SelectGroup></SelectContent>
        </Select>
      </div>
      <div class="mt-2.5 flex flex-wrap items-center justify-between gap-2 border-t border-gray-100 pt-2.5">
        <span class="text-xs tabular-nums text-gray-500">
          {{ t("modelPage.summaryCount", { shown: modelPageState.filteredItems.length, total: modelStore.models.length }) }}
        </span>
        <Button
          v-if="hasActiveFilters"
          type="button"
          variant="ghost"
          size="sm"
          class="h-7 min-h-0 gap-1.5 px-2 text-xs text-gray-600 hover:text-gray-900 sm:h-7 sm:min-h-0"
          @click="resetFilters"
        >
          <RotateCcw class="h-3.5 w-3.5" />
          {{ t("modelPage.filters.reset") }}
        </Button>
      </div>
    </div>

    <template v-if="!isInitialLoading && !modelStore.error && !modelPageState.isPageEmpty">
      <div
        v-if="modelPageState.isSearchEmpty"
        class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-gray-200 bg-white py-16 text-center text-gray-500"
      >
        <Search class="h-9 w-9 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("modelPage.noSearchResults") }}</p>
        <Button variant="outline" size="sm" @click="resetFilters">
          <RotateCcw class="h-3.5 w-3.5" />
          {{ t("modelPage.filters.reset") }}
        </Button>
      </div>

      <template v-else>
        <ModelBatchSelectionBar
          v-model:page="batchPage"
          v-model:page-size="batchPageSize"
          :selected="batchSelected.size"
          :all="batchAll"
          :total="modelPageState.filteredItems.length"
          :limit="batchLimit"
          prefix="model-library"
          @select-page="batchSelectPage"
          @open="batchOpen = true"
        />
        <ModelCards
          class="md:hidden"
          :class="{ 'opacity-60 transition-opacity': modelStore.loading }"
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
          :class="{ 'opacity-60 transition-opacity': modelStore.loading }"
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
    :provider-id="null"
    :provider-key="''"
    :providers="providerStore.providers"
    :default-provider-id="defaultCreateProviderId"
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
