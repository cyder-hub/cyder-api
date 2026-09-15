<script setup lang="ts">
import { ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { ArrowLeftRight, Loader2, Search } from "lucide-vue-next";

import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import ModelCards from "./components/ModelCards.vue";
import ModelTable from "./components/ModelTable.vue";
import { useModelList } from "./composables/useModelList";
import * as providerService from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type { ModelSummaryItem } from "@/services/types";
import { useI18n } from "vue-i18n";
import ModelEditSheet from "@/pages/model-edit/components/ModelEditSheet.vue";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const editorOpen = ref(false);
const editingModelId = ref<number | null>(null);

const {
  query,
  providerFilter,
  kindFilter,
  billingFilter,
  sourceFilter,
  enabledFilter,
  providerOptions,
  sourceOptions,
  logicalNamesByModelId,
  modelStore,
  modelPageState,
} = useModelList();

const openModel = (id: number) => {
  void router.push({ name: "Model", query: { ...route.query, edit: String(id) } });
};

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
  void router.replace({ name: "Model", query });
});

const testModel = async (model: ModelSummaryItem) => {
  const sourceId =
    model.source_config.model_default_source_id ??
    model.source_config.bindings.find((source) => source.is_enabled)?.source_id ??
    model.source_config.bindings[0]?.source_id;
  if (!sourceId) {
    toastController.error(t("modelPage.testUnavailable"));
    return;
  }
  try {
    await providerService.checkProviderConnection(model.provider_id, sourceId, {
      model_id: model.id,
    });
    toastController.success(t("modelPage.testSuccess", { name: model.public_name }));
  } catch {
    toastController.error(t("modelPage.testFailed", { name: model.public_name }));
  }
};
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

    <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-6">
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
      <Select v-model="kindFilter">
        <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.kind')" /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
          <SelectItem v-for="kind in ['CHAT', 'EMBEDDING', 'RERANK']" :key="kind" :value="kind">{{ t(`modelKinds.${kind}`) }}</SelectItem>
        </SelectGroup></SelectContent>
      </Select>
      <Select v-model="billingFilter">
        <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.billing')" /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
          <SelectItem value="FREE">{{ t("modelBilling.mode.FREE") }}</SelectItem>
          <SelectItem value="METERED">{{ t("modelBilling.mode.METERED") }}</SelectItem>
        </SelectGroup></SelectContent>
      </Select>
      <Select v-model="sourceFilter">
        <SelectTrigger class="w-full"><SelectValue :placeholder="t('modelPage.filters.source')" /></SelectTrigger>
        <SelectContent><SelectGroup>
          <SelectItem value="ALL">{{ t("common.all") }}</SelectItem>
          <SelectItem v-for="source in sourceOptions" :key="source" :value="source">{{ source }}</SelectItem>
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
        <ModelCards
          class="md:hidden"
          :models="modelPageState.filteredItems"
          :logical-names-by-model-id="logicalNamesByModelId"
          @open="openModel"
          @test="testModel"
        />
        <ModelTable
          class="hidden md:block"
          :models="modelPageState.filteredItems"
          :logical-names-by-model-id="logicalNamesByModelId"
          @open="openModel"
          @test="testModel"
        />
      </template>
    </template>
  </CrudPageLayout>

  <ModelEditSheet v-model:open="editorOpen" :model-id="editingModelId" />
</template>
