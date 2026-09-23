<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex items-center justify-between gap-3">
      <SectionHeader
        :title="$t('providerEditPage.sectionModels')"
        :help="$t('providerEditPage.sections.modelsDescription')"
        :help-label="$t('providerEditPage.sectionModels')"
      />
      <div class="flex items-center gap-2">
        <Button variant="outline" size="sm" :disabled="diagnosticsBusy || !editingData.id" @click="emit('checkAll')">
          <Activity class="mr-1.5 h-4 w-4" />
          {{ $t("providerEditPage.diagnostics.checkAllModels") }}
        </Button>
        <Button variant="outline" size="sm" @click="addModel">
          <Plus class="mr-1.5 h-4 w-4" />
          {{ $t("providerEditPage.buttonAddModel") }}
        </Button>
      </div>
    </div>

    <div
      v-if="editingData.models.length === 0"
      class="flex items-center justify-center border border-dashed border-gray-200 py-10 text-sm text-gray-500"
    >
      {{ $t("providerEditPage.alert.noModels") }}
    </div>

    <div v-else class="space-y-3 md:hidden">
      <MobileCrudCard
        v-for="(model, index) in editingData.models"
        :key="model.id ?? index"
        :title="model.public_name || $t('providerEditPage.placeholderModelId')"
        :description="model.upstream_model_name || undefined"
      >
        <div class="space-y-3 text-sm">
          <div>
            <p class="text-xs text-gray-500">{{ $t("modelPage.table.capabilities") }}</p>
            <div class="mt-1.5 flex flex-wrap gap-1.5">
              <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="text-[11px]">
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
          <Badge :variant="model.is_enabled ? 'secondary' : 'outline'">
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
                <DropdownMenuItem variant="destructive" @select="handleDeleteModel(index)">
                  {{ $t("common.delete") }}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          </div>
        </template>
      </MobileCrudCard>
    </div>

    <div v-if="editingData.models.length" class="hidden overflow-hidden border border-gray-200 md:block">
      <Table scroll container-class="h-auto max-h-[32rem]">
        <TableHeader sticky>
          <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
            <TableHead>{{ $t("providerEditPage.tableHeaderModelId") }}</TableHead>
            <TableHead>{{ $t("providerEditPage.tableHeaderMappedModelId") }}</TableHead>
            <TableHead>{{ $t("modelPage.table.capabilities") }}</TableHead>
            <TableHead>{{ $t("modelPage.table.operations") }}</TableHead>
            <TableHead>{{ $t("providerEditPage.linkedLogical.title") }}</TableHead>
            <TableHead>{{ $t("providerEditPage.labelEnabled") }}</TableHead>
            <TableHead class="text-right">{{ $t("common.actions") }}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow v-for="(model, index) in editingData.models" :key="model.id ?? index">
            <TableCell class="max-w-52 truncate font-mono text-sm font-medium">
              {{ model.public_name }}
            </TableCell>
            <TableCell class="max-w-52 truncate font-mono text-xs text-gray-500">
              {{ model.upstream_model_name || $t("common.notAvailable") }}
            </TableCell>
            <TableCell>
              <div class="flex max-w-md flex-wrap gap-1.5">
                <Badge v-for="capability in model.capabilities" :key="capability" variant="outline" class="text-[11px]">
                  {{ $t(`modelCapabilities.items.${capability}.label`) }}
                </Badge>
              </div>
            </TableCell>
            <TableCell>
              <div class="flex flex-wrap items-center gap-1.5">
                <Badge
                  v-for="operation in model.channel_operations.filter((item) => item.executable)"
                  :key="operation.operation"
                  variant="secondary"
                  class="text-[11px]"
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
              <Badge :variant="model.is_enabled ? 'secondary' : 'outline'">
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
                    <DropdownMenuItem variant="destructive" @select="handleDeleteModel(index)">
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
    :channel-type="editingData.channel_type"
    @saved="handleCreateModelSaved"
  />
</template>
<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import * as modelService from "@/services/models";
import { confirm, toastController } from "@/services/uiFeedback";
import { useCatalogStoreRefresh } from "@/composables/useCatalogStoreRefresh";
import type { EditingProviderData } from "../types";
import type { EditingModelData } from "@/pages/model-edit/types";
import ModelEditSheet from "@/pages/model-edit/components/ModelEditSheet.vue";
import ModelCreateSheet from "@/pages/model-edit/components/ModelCreateSheet.vue";
import ProviderModelLogicalLinks from "./ProviderModelLogicalLinks.vue";
import MobileCrudCard from "@/components/MobileCrudCard.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { Activity, Plus } from "lucide-vue-next";
import DiagnosticStatusButton from "./DiagnosticStatusButton.vue";
import type { QuickDiagnosticDisplay } from "../types";

const { t: $t } = useI18n();
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
defineProps<{
  diagnosticStates: Record<number, QuickDiagnosticDisplay | undefined>;
  diagnosticsBusy?: boolean;
}>();
const isSheetOpen = ref(false);
const sheetModelId = ref<number | null>(null);
const isCreateSheetOpen = ref(false);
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
