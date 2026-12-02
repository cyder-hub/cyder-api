<template>
  <section class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <SectionHeader
        :title="$t('providerEditPage.sectionModels')"
        :help="$t('providerEditPage.sections.modelsDescription')"
        :help-label="$t('providerEditPage.sectionModels')"
      />
      <div class="flex flex-wrap items-center gap-2">
        <Button v-if="canDiscover" variant="outline" size="sm" @click="isDiscoveryOpen = true">
          <Download class="mr-1.5 h-4 w-4" />{{ $t("modelDiscovery.open") }}
        </Button>
        <Button variant="outline" size="sm" :disabled="diagnosticsBusy || !editingData.id" @click="emit('checkAll')">
          <Activity class="mr-1.5 h-4 w-4" />
          {{ $t("providerEditPage.diagnostics.checkAllModels") }}
        </Button>
        <Button size="sm" @click="addModel">
          <Plus class="mr-1.5 h-4 w-4" />
          {{ $t("providerEditPage.buttonAddModel") }}
        </Button>
      </div>
    </div>

    <div v-if="editingData.models.length" class="relative">
      <Search class="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-gray-400" />
      <Input
        v-model="modelSearch"
        :placeholder="$t('providerEditPage.modelSearchPlaceholder')"
        class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
      />
      <Button
        v-if="modelSearch"
        type="button"
        variant="ghost"
        size="icon-sm"
        class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
        :aria-label="$t('common.clear')"
        @click="modelSearch = ''"
      >
        <X class="h-3.5 w-3.5" />
      </Button>
    </div>

    <ModelBatchSelectionBar
      v-if="editingData.id && filteredModels.length"
      v-model:page="batchPage"
      v-model:page-size="batchPageSize"
      :selected="batchSelected.size"
      :all="batchAll"
      :total="filteredModels.length"
      :limit="batchLimit"
      prefix="provider-models"
      @select-page="batchSelectPage"
      @open="batchOpen = true"
    />

    <div
      v-if="editingData.models.length === 0"
      class="flex items-center justify-center rounded-xl border border-dashed border-gray-200 py-10 text-sm text-gray-500"
    >
      {{ $t("providerEditPage.alert.noModels") }}
    </div>

    <div
      v-else-if="filteredModels.length === 0"
      class="flex flex-col items-center justify-center gap-2 rounded-xl border border-dashed border-gray-200 py-10 text-sm text-gray-500"
    >
      <span>{{ $t("modelPage.noSearchResults") }}</span>
      <Button variant="outline" size="sm" @click="modelSearch = ''">{{ $t("common.clear") }}</Button>
    </div>

    <div v-else class="space-y-3 md:hidden">
      <MobileCrudCard
        v-for="(model, index) in shownModels"
        :key="model.id ?? index"
        :title="model.public_name || $t('providerEditPage.placeholderModelId')"
        :description="model.upstream_model_name || undefined"
      >
        <template #title>
          <Button
            v-if="model.id"
            variant="link"
            class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 sm:h-auto"
            @click="handleOpenModelEditSheet(model.id)"
          >
            {{ model.public_name || $t("providerEditPage.placeholderModelId") }}
          </Button>
          <span v-else class="font-mono text-sm font-semibold text-gray-900">
            {{ model.public_name || $t("providerEditPage.placeholderModelId") }}
          </span>
        </template>
        <div class="space-y-3 text-sm">
          <div>
            <p class="text-xs text-gray-500">{{ $t("modelPage.table.capabilities") }}</p>
            <div class="mt-1.5 flex flex-wrap gap-1.5">
              <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700">
                {{ $t(`modelCapabilities.items.${capability}.label`) }}
              </Badge>
            </div>
          </div>
          <ProviderModelLogicalLinks
            v-if="model.id"
            :model-id="model.id"
            :logical-models="logicalModelStore.items"
            :loading="logicalModelStore.loading"
            :error="logicalModelStore.error"
          />
        </div>

        <template #header>
          <Checkbox v-if="model.id" :model-value="batchSelected.has(model.id)" :aria-label="$t('modelBatch.selectModel',{name:model.public_name})" @update:model-value="batchToggle(model.id,$event===true)" />
          <Badge
            :class="model.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
            class="gap-1.5 font-medium"
          >
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="model.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
          </Badge>
        </template>

        <template #actions>
          <div class="flex flex-wrap items-center gap-1">
            <DiagnosticStatusButton
              :state="diagnosticStates[model.id ?? -1]?.status ?? 'unchecked'"
              :details="diagnosticStates[model.id ?? -1]"
              :disabled="!model.id"
              :label="$t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
              @run="model.id && emit('checkSingle', model.id)"
            />
            <Button v-if="model.id" variant="ghost" size="sm" @click="handleOpenModelEditSheet(model.id)">
              {{ $t("common.edit") }}
            </Button>
            <DropdownMenu v-if="model.id">
              <DropdownMenuTrigger as-child>
                <Button variant="ghost" size="sm">{{ $t("common.more") }}</Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem @select="handleOpenModelEditSheet(model.id)">
                  {{ $t("common.edit") }}
                </DropdownMenuItem>
                <DropdownMenuItem @select="emit('advanced', model.id)">
                  {{ $t("providerEditPage.diagnostics.advancedAction") }}
                </DropdownMenuItem>
                <DropdownMenuItem variant="destructive" @select="handleDeleteModel(editingData.models.indexOf(model))">
                  {{ $t("common.delete") }}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </template>
      </MobileCrudCard>
    </div>

    <div v-if="filteredModels.length" class="hidden overflow-hidden rounded-xl border border-gray-200/80 md:block">
      <Table scroll container-class="h-auto max-h-[32rem]">
        <TableHeader sticky>
          <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead class="w-12 text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("modelBatch.select") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("providerEditPage.tableHeaderModelId") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("providerEditPage.tableHeaderMappedModelId") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("modelPage.table.capabilities") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("modelPage.table.operations") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("providerEditPage.linkedLogical.title") }}</TableHead>
            <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("providerEditPage.labelEnabled") }}</TableHead>
            <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("common.actions") }}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow
            v-for="(model, index) in shownModels"
            :key="model.id ?? index"
            :data-model-id="model.id"
            class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
          >
            <TableCell>
              <Checkbox v-if="model.id" :model-value="batchSelected.has(model.id)" :aria-label="$t('modelBatch.selectModel',{name:model.public_name})" @update:model-value="batchToggle(model.id,$event===true)" />
            </TableCell>
            <TableCell class="max-w-52">
              <Button
                v-if="model.id"
                variant="link"
                class="h-auto max-w-full truncate p-0 text-left font-mono text-sm font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
                @click="handleOpenModelEditSheet(model.id)"
              >
                {{ model.public_name }}
              </Button>
              <span v-else class="block truncate font-mono text-sm font-medium text-gray-900">
                {{ model.public_name }}
              </span>
            </TableCell>
            <TableCell class="max-w-52 truncate font-mono text-xs text-gray-500">
              {{ model.upstream_model_name || $t("common.notAvailable") }}
            </TableCell>
            <TableCell>
              <div class="flex max-w-md flex-wrap gap-1">
                <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="border-gray-200/80 bg-gray-50/80 text-[11px] font-normal text-gray-700">
                  {{ $t(`modelCapabilities.items.${capability}.label`) }}
                </Badge>
              </div>
            </TableCell>
            <TableCell>
              <div class="flex flex-wrap items-center gap-1">
                <Badge
                  v-for="operation in model.channel_operations.filter((item) => item.executable)"
                  :key="operation.operation"
                  variant="secondary"
                  class="bg-gray-100 text-[11px] font-normal text-gray-700"
                >
                  {{ $t(`modelOperations.${operation.operation}`) }}
                </Badge>
              </div>
            </TableCell>
            <TableCell class="max-w-64">
              <ProviderModelLogicalLinks
                v-if="model.id"
                :model-id="model.id"
                :logical-models="logicalModelStore.items"
                :loading="logicalModelStore.loading"
                :error="logicalModelStore.error"
              />
            </TableCell>
            <TableCell>
              <Badge
                :class="model.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="model.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ model.is_enabled ? $t("common.enabled") : $t("common.disabled") }}
              </Badge>
            </TableCell>
            <TableCell>
              <div class="flex items-center justify-end gap-1">
                <DiagnosticStatusButton
                  :state="diagnosticStates[model.id ?? -1]?.status ?? 'unchecked'"
                  :details="diagnosticStates[model.id ?? -1]"
                  :disabled="!model.id"
                  :label="$t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
                  @run="model.id && emit('checkSingle', model.id)"
                />
                <Button v-if="model.id" variant="ghost" size="sm" class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950" @click="handleOpenModelEditSheet(model.id)">
                  {{ $t("common.edit") }}
                </Button>
                <DropdownMenu v-if="model.id">
                  <DropdownMenuTrigger as-child>
                    <Button variant="ghost" size="icon-sm" class="h-8 w-8 text-gray-500 hover:text-gray-900" :aria-label="$t('common.more')">
                      <MoreHorizontal class="h-4 w-4" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem @select="handleOpenModelEditSheet(model.id)">
                      {{ $t("common.edit") }}
                    </DropdownMenuItem>
                    <DropdownMenuItem @select="emit('advanced', model.id)">
                      {{ $t("providerEditPage.diagnostics.advancedAction") }}
                    </DropdownMenuItem>
                    <DropdownMenuItem variant="destructive" @select="handleDeleteModel(editingData.models.indexOf(model))">
                      {{ $t("common.delete") }}
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>
              </div>
            </TableCell>
          </TableRow>
        </TableBody>
      </Table>
    </div>
  </section>

  <ModelEditSheet
    v-model:open="isSheetOpen"
    :model-id="sheetModelId"
    @saved="handleModelSheetSaved"
  />
  <ModelCreateSheet
    v-model:open="isCreateSheetOpen"
    :provider-id="editingData.id"
    :provider-key="editingData.provider_key"
    :channel-type="editingData.channel_type"
    @saved="handleCreateModelSaved"
  />
  <ModelBatchDialog v-model:open="batchOpen" :models="batchModels" :context-key="batchContext" @refreshed="refreshBatchModels" />
  <ProviderModelDiscoveryDialog
    v-model:open="isDiscoveryOpen"
    :provider-id="editingData.id"
    @refreshed="handleDiscoveryRefresh"
  />
</template>
<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import * as modelService from "@/services/models";
import { confirm, toastController } from "@/services/uiFeedback";
import { useCatalogStoreRefresh } from "@/composables/useCatalogStoreRefresh";
import type { EditingProviderData } from "../types";
import type { EditingModelData } from "@/pages/model-edit/types";
import ModelEditSheet from "@/pages/model-edit/components/ModelEditSheet.vue";
import ModelCreateSheet from "@/pages/model-edit/components/ModelCreateSheet.vue";
import ProviderModelDiscoveryDialog from "./ProviderModelDiscoveryDialog.vue";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import type { ProviderListItem } from "@/services/types";
import ProviderModelLogicalLinks from "./ProviderModelLogicalLinks.vue";
import MobileCrudCard from "@/components/MobileCrudCard.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import ModelBatchDialog from "@/components/model/ModelBatchDialog.vue";
import ModelBatchSelectionBar from "@/components/model/ModelBatchSelectionBar.vue";
import { useModelBatchSelection } from "@/components/model/useModelBatchSelection";
import { Checkbox } from "@/components/ui/checkbox";
import { getProviderDetail } from "@/services/providers";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Activity, Download, MoreHorizontal, Plus, Search, X } from "lucide-vue-next";
import DiagnosticStatusButton from "./DiagnosticStatusButton.vue";
import type { QuickDiagnosticDisplay } from "../types";

const { t: $t } = useI18n();
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
defineProps<{
  diagnosticStates: Record<number, QuickDiagnosticDisplay | undefined>;
  diagnosticsBusy?: boolean;
}>();
const modelSearch = ref("");
const batchPage = ref(1);
const batchPageSize = ref(50);
const filteredModels = computed(() => {
  const query = modelSearch.value.trim().toLowerCase();
  if (!query) return editingData.value.models;
  return editingData.value.models.filter(
    (model) =>
      model.public_name.toLowerCase().includes(query) ||
      (model.upstream_model_name ?? "").toLowerCase().includes(query),
  );
});
const shownModels = computed(() => filteredModels.value.slice((batchPage.value - 1) * batchPageSize.value, batchPage.value * batchPageSize.value));
const batchVisible = computed(() => shownModels.value.flatMap(model => model.id === null ? [] : [{ ...model, id: model.id, provider_id: editingData.value.id! }]));
const batchContext = computed(() => JSON.stringify([editingData.value.id, modelSearch.value.trim(), batchPage.value, batchPageSize.value]));
const { selected: batchSelected, selectedModels: batchModels, all: batchAll, limit: batchLimit, open: batchOpen, toggle: batchToggle, selectPage: batchSelectPage } = useModelBatchSelection(batchVisible, batchContext);
watch(() => editingData.value.id, () => { batchPage.value = 1; modelSearch.value = ""; });
watch(modelSearch, () => { batchPage.value = 1; });
watch(() => filteredModels.value.length, count => { batchPage.value = Math.min(batchPage.value, Math.max(1, Math.ceil(count / batchPageSize.value))); });
const refreshBatchModels = async () => {
  const id = editingData.value.id;
  if (!id) return;
  try { const detail = await getProviderDetail(id); if (editingData.value.id === id) handleDiscoveryRefresh(detail); }
  catch { toastController.warn($t("modelBatch.refreshFailed")); }
};

const isSheetOpen = ref(false);
const sheetModelId = ref<number | null>(null);
const isCreateSheetOpen = ref(false);
const isDiscoveryOpen = ref(false);
const channelDefinitions = useChannelDefinitionStore();
const canDiscover = computed(() => !!editingData.value.id && channelDefinitions.byType.get(editingData.value.channel_type)?.model_discovery.supported === true);
const { logicalModelStore, refreshCatalogStores } = useCatalogStoreRefresh();

onMounted(() => {
  void logicalModelStore.fetchList().catch(() => undefined);
});

const handleOpenModelEditSheet = (modelId: number) => {
  sheetModelId.value = modelId;
  isSheetOpen.value = true;
};

const handleModelSheetSaved = (savedModel: EditingModelData) => {
  const model = editingData.value.models.find((item) => item.id === savedModel.id);
  if (!model) return;

  Object.assign(model, {
    revision: savedModel.revision,
    public_name: savedModel.public_name,
    upstream_model_name: savedModel.upstream_model_name,
    capabilities: [...savedModel.capabilities],
    default_image_tool_model_id: savedModel.default_image_tool_model_id,
    billing_profiles: [...savedModel.billing_profiles],
    channel_operations: [...savedModel.channel_operations],
    is_enabled: savedModel.is_enabled,
    direct_access_enabled: savedModel.direct_access_enabled,
  });
};

const handleCreateModelSaved = (savedModel: EditingModelData) => {
  const model: EditingProviderData["models"][number] = {
    id: savedModel.id,
    revision: savedModel.revision,
    public_name: savedModel.public_name,
    upstream_model_name: savedModel.upstream_model_name,
    capabilities: [...savedModel.capabilities],
    default_image_tool_model_id: savedModel.default_image_tool_model_id,
    billing_profiles: [...savedModel.billing_profiles],
    channel_operations: [...savedModel.channel_operations],
    is_enabled: savedModel.is_enabled,
    direct_access_enabled: savedModel.direct_access_enabled,
    isEditing: false,
    checkStatus: "unchecked",
  };
  editingData.value.models.push(model);
};

const handleDiscoveryRefresh = (detail: ProviderListItem) => {
  if (detail.provider.id !== editingData.value.id) return;
  editingData.value.models = detail.models.map(model => ({
    id: model.id, revision: model.revision, public_name: model.public_name,
    upstream_model_name: model.upstream_model_name, capabilities: [...model.capabilities],
    default_image_tool_model_id: model.default_image_tool_model_id,
    billing_profiles: [...model.billing_profiles], channel_operations: [...model.channel_operations],
    is_enabled: model.is_enabled, direct_access_enabled: model.direct_access_enabled,
    isEditing: false, checkStatus: "unchecked" as const,
  }));
};

const emit = defineEmits<{
  (e: "checkSingle", modelId: number): void;
  (e: "checkAll"): void;
  (e: "advanced", modelId: number): void;
}>();

const addModel = () => {
  if (!editingData.value.id) {
    toastController.warn($t("providerEditPage.alert.providerNotSavedForModel"));
    return;
  }
  isCreateSheetOpen.value = true;
};

const handleDeleteModel = async (index: number) => {
  const data = editingData.value;
  const modelItem = data.models[index];

  if (modelItem.id) {
    if (!data.id) {
      toastController.warn(
        $t("providerEditPage.alert.providerNotSavedForModelDelete"),
      );
      return;
    }

    if (!(await confirm({
      title: $t("lifecycle.deleteModel.title", { name: modelItem.public_name }),
      description: $t("lifecycle.deleteModel.description"),
      confirmText: $t("lifecycle.deleteModel.confirm"),
    }))) return;
    try {
      await modelService.deleteModel(modelItem.id, modelItem.revision);
      const currentIndex = data.models.findIndex((item) => item.id === modelItem.id);
      if (currentIndex >= 0) data.models.splice(currentIndex, 1);
      toastController.success($t("providerEditPage.alert.modelDeleteSuccess"));
      await refreshCatalogStores();
    } catch (error) {
      toastController.error($t("common.unknownError"), String(error));
    }
  } else {
    data.models.splice(index, 1);
  }
};

</script>
