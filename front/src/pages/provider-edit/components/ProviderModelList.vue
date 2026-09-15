<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex items-center justify-between gap-3">
      <SectionHeader
        :title="$t('providerEditPage.sectionModels')"
        :help="$t('providerEditPage.sections.modelsDescription')"
        :help-label="$t('providerEditPage.sectionModels')"
      />
      <Button variant="outline" size="sm" @click="addModel">
        <Plus class="mr-1.5 h-4 w-4" />
        {{ $t("providerEditPage.buttonAddModel") }}
      </Button>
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
          <div class="grid grid-cols-2 gap-3">
            <div>
              <p class="text-xs text-gray-500">{{ $t("modelBilling.label") }}</p>
              <ModelBillingStatus
                v-if="model.billing_readiness"
                class="mt-1.5"
                :billing-mode="model.billing_mode"
                :readiness="model.billing_readiness"
              />
              <Badge v-else variant="outline" class="mt-1.5">
                {{ $t(`modelBilling.mode.${model.billing_mode}`) }}
              </Badge>
            </div>
            <div>
              <p class="text-xs text-gray-500">{{ $t("providerEditPage.modelSourceConfig.title") }}</p>
              <div class="mt-1.5 flex flex-wrap items-center gap-1.5">
                <Badge variant="secondary">
                  {{ model.source_config?.source_selection_mode === "EXPLICIT" ? $t("providerEditPage.modelSourceConfig.explicit") : $t("modelPage.allSources") }}
                </Badge>
                <span v-if="model.source_config?.declared_source_count" class="text-xs text-gray-500">
                  {{ $t("providerEditPage.modelSourceConfig.selectedCount", { count: model.source_config.declared_source_count }) }}
                </span>
              </div>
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
            <Button
              variant="ghost"
              size="sm"
              :disabled="model.checkStatus === 'checking'"
              :title="model.checkMessage"
              @click="emit('checkSingle', index)"
            >
              <Loader2 v-if="model.checkStatus === 'checking'" class="mr-1.5 h-4 w-4 animate-spin" />
              {{ $t("modelPage.actions.test") }}
            </Button>
            <Button
              v-if="model.id"
              variant="ghost"
              size="sm"
              @click="openQuickPublish(index)"
            >
              {{ $t("lifecycle.quickPublish.action") }}
            </Button>
            <DropdownMenu v-if="model.id">
              <DropdownMenuTrigger as-child>
                <Button variant="ghost" size="sm">{{ $t("common.more") }}</Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem @select="handleOpenModelEditSheet(model.id)">
                  {{ $t("common.edit") }}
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
            <TableHead>{{ $t("modelBilling.label") }}</TableHead>
            <TableHead>{{ $t("providerEditPage.modelSourceConfig.title") }}</TableHead>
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
              <ModelBillingStatus
                v-if="model.billing_readiness"
                :billing-mode="model.billing_mode"
                :readiness="model.billing_readiness"
              />
              <Badge v-else variant="outline">
                {{ $t(`modelBilling.mode.${model.billing_mode}`) }}
              </Badge>
            </TableCell>
            <TableCell>
              <div class="flex flex-wrap items-center gap-1.5">
                <Badge variant="secondary">
                  {{ model.source_config?.source_selection_mode === "EXPLICIT" ? $t("providerEditPage.modelSourceConfig.explicit") : $t("modelPage.allSources") }}
                </Badge>
                <span v-if="model.source_config?.declared_source_count" class="text-xs text-gray-500">
                  {{ $t("providerEditPage.modelSourceConfig.selectedCount", { count: model.source_config.declared_source_count }) }}
                </span>
                <Badge
                  v-if="model.source_config?.warnings.length"
                  variant="outline"
                  class="text-xs text-amber-700"
                >
                  {{ $t("providerEditPage.modelSourceConfig.warningCount", { count: model.source_config.warnings.length }) }}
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
                <Button
                  variant="ghost"
                  size="sm"
                  :disabled="model.checkStatus === 'checking'"
                  :title="model.checkMessage"
                  @click="emit('checkSingle', index)"
                >
                  <Loader2 v-if="model.checkStatus === 'checking'" class="mr-1.5 h-4 w-4 animate-spin" />
                  {{ $t("modelPage.actions.test") }}
                </Button>
                <Button
                  v-if="model.id"
                  variant="ghost"
                  size="sm"
                  @click="openQuickPublish(index)"
                >
                  {{ $t("lifecycle.quickPublish.action") }}
                </Button>
                <DropdownMenu v-if="model.id">
                  <DropdownMenuTrigger as-child>
                    <Button variant="ghost" size="sm">{{ $t("common.more") }}</Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end">
                    <DropdownMenuItem @select="handleOpenModelEditSheet(model.id)">
                      {{ $t("common.edit") }}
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
    :sources="editingData.upstream_sources"
    @saved="handleCreateModelSaved"
  />
  <QuickPublishDialog
    v-model:open="quickPublishOpen"
    :model-name="quickPublishModel?.public_name ?? ''"
    :pending="quickPublishPending"
    :error="quickPublishError"
    @submit="submitQuickPublish"
  />
  <LifecycleImpactDialog
    :open="lifecycle.open.value"
    :title="lifecycle.intent.value?.title ?? ''"
    :description="lifecycle.intent.value?.description ?? ''"
    :confirm-label="lifecycle.intent.value?.confirmLabel ?? ''"
    :preview="lifecycle.mutation.preview.value"
    :phase="lifecycle.mutation.phase.value"
    :error="lifecycle.mutation.error.value"
    :committed-runtime-failure="lifecycle.mutation.committedRuntimeFailure.value"
    :refresh-error="lifecycle.mutation.refreshError.value"
    :danger="lifecycleDanger"
    @cancel="lifecycle.close"
    @confirm="lifecycle.confirm"
    @repreview="lifecycle.repreview"
  />
</template>
<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import * as modelService from "@/services/models";
import * as logicalModelService from "@/services/logicalModels";
import { toastController } from "@/services/uiFeedback";
import { normalizeLifecycleError } from "@/composables/lifecycleErrors";
import { useLifecycleDialog } from "@/composables/useLifecycleDialog";
import { useLifecycleStoreRefresh } from "@/composables/useLifecycleStoreRefresh";
import type { EditingProviderData } from "../types";
import type { EditingModelData } from "@/pages/model-edit/types";
import LifecycleImpactDialog from "@/components/lifecycle/LifecycleImpactDialog.vue";
import QuickPublishDialog from "@/components/lifecycle/QuickPublishDialog.vue";
import ModelEditSheet from "@/pages/model-edit/components/ModelEditSheet.vue";
import ModelCreateSheet from "@/pages/model-edit/components/ModelCreateSheet.vue";
import ModelBillingStatus from "@/pages/model/components/ModelBillingStatus.vue";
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
import { Loader2, Plus } from "lucide-vue-next";

const { t: $t } = useI18n();
const editingData = defineModel<EditingProviderData>("editingData", { required: true });
const isSheetOpen = ref(false);
const sheetModelId = ref<number | null>(null);
const isCreateSheetOpen = ref(false);
const quickPublishOpen = ref(false);
const quickPublishIndex = ref<number | null>(null);
const quickPublishPending = ref(false);
const quickPublishError = ref<string | null>(null);
const { logicalModelStore, refreshLifecycleStores } = useLifecycleStoreRefresh();
const lifecycle = useLifecycleDialog(refreshLifecycleStores);
const quickPublishModel = computed(() =>
  quickPublishIndex.value === null
    ? null
    : editingData.value.models[quickPublishIndex.value] ?? null,
);
const lifecycleDanger = computed(() =>
  lifecycle.mutation.preview.value?.projection.operation.startsWith("DELETE") ?? false,
);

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
    model_kind: savedModel.model_kind,
    billing_mode: savedModel.billing_mode,
    persisted_billing_mode: savedModel.billing_mode,
    billing_readiness: savedModel.billing_readiness,
    source_config: savedModel.source_config,
    is_enabled: savedModel.is_enabled,
    is_direct_access_enabled: savedModel.direct_access_enabled,
  });
};

const handleCreateModelSaved = (savedModel: EditingModelData) => {
  const model: EditingProviderData["models"][number] = {
    id: savedModel.id,
    revision: savedModel.revision,
    public_name: savedModel.public_name,
    upstream_model_name: savedModel.upstream_model_name,
    model_kind: savedModel.model_kind,
    billing_mode: savedModel.billing_mode,
    persisted_billing_mode: savedModel.billing_mode,
    billing_readiness: savedModel.billing_readiness,
    source_config: savedModel.source_config,
    is_enabled: savedModel.is_enabled,
    is_direct_access_enabled: savedModel.direct_access_enabled,
    isEditing: false,
    checkStatus: "unchecked",
  };
  editingData.value.models.push(model);
};

const emit = defineEmits<{
  (e: "checkSingle", index: number): void;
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

    const reconcileCommittedDelete = () => {
      const currentIndex = data.models.findIndex((item) => item.id === modelItem.id);
      if (currentIndex >= 0) data.models.splice(currentIndex, 1);
    };
    await lifecycle.show({
      title: $t("lifecycle.deleteModel.title", { name: modelItem.public_name }),
      description: $t("lifecycle.deleteModel.description"),
      confirmLabel: $t("lifecycle.deleteModel.confirm"),
      preview: () => modelService.previewModelDeletion(modelItem.id!),
      apply: (preview) =>
        modelService.applyModelDeletion(modelItem.id!, {
          contract_version: preview.projection.contract_version,
          state_fingerprint: preview.state_fingerprint,
        }),
      onApplied: () => {
        reconcileCommittedDelete();
        toastController.success($t("providerEditPage.alert.modelDeleteSuccess"));
      },
      onCommitted: reconcileCommittedDelete,
    });
  } else {
    data.models.splice(index, 1);
  }
};

function openQuickPublish(index: number): void {
  if (!editingData.value.models[index]?.id || quickPublishPending.value) return;
  quickPublishIndex.value = index;
  quickPublishError.value = null;
  quickPublishOpen.value = true;
}

async function submitQuickPublish(name: string | undefined): Promise<void> {
  const model = quickPublishModel.value;
  if (!model?.id || quickPublishPending.value) return;
  quickPublishPending.value = true;
  quickPublishError.value = null;
  try {
    const outcome = await modelService.quickPublishLogicalModel(
      model.id,
      name ? { name } : {},
    );
    if (outcome.outcome === "CREATED") {
      quickPublishOpen.value = false;
      toastController.success($t("lifecycle.quickPublish.created", { name: outcome.logical_model.public_name }));
      await refreshLifecycleStores();
      return;
    }
    if (outcome.outcome === "UNCHANGED") {
      quickPublishOpen.value = false;
      toastController.info($t("lifecycle.quickPublish.unchanged", { name: outcome.logical_model.public_name }));
      await refreshLifecycleStores();
      return;
    }

    quickPublishOpen.value = false;
    await lifecycle.show({
      title: $t("lifecycle.switch.title", { name: outcome.logical_model.public_name }),
      description: $t("lifecycle.switch.description"),
      confirmLabel: $t("lifecycle.switch.confirm"),
      preview: () =>
        logicalModelService.previewCurrentLogicalModelTargetSwitch(
          outcome.logical_model.id,
          model.id!,
        ),
      apply: (preview) =>
        logicalModelService.applyPreviewedLogicalModelTargetSwitch(
          outcome.logical_model.id,
          model.id!,
          preview,
        ),
      onApplied: () => {
        toastController.success($t("lifecycle.switch.success", { name: outcome.logical_model.public_name }));
      },
    });
  } catch (error) {
    const normalized = normalizeLifecycleError(error);
    if (normalized.committedRuntimeFailure) {
      quickPublishOpen.value = false;
      toastController.warn(
        $t("lifecycle.committedTitle"),
        $t("lifecycle.committedDescription"),
      );
      await refreshLifecycleStores().catch((refreshError) => {
        console.error("Failed to refresh after committed quick publish:", refreshError);
      });
    } else {
      quickPublishError.value = normalized.publicNameConflict
        ? $t("lifecycle.quickPublish.publicNameConflict", {
            name: normalized.publicNameConflict.publicName,
            owners: normalized.publicNameConflict.owners
              .map((owner) => `${owner.base_name} (#${owner.logical_model_id})`)
              .join(", "),
          })
        : normalized.message;
    }
  } finally {
    quickPublishPending.value = false;
  }
}

</script>
