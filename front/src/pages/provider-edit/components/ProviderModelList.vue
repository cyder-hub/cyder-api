<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <SectionHeader
      :title="$t('providerEditPage.sectionModels')"
      :help="$t('providerEditPage.sections.modelsDescription')"
      :help-label="$t('providerEditPage.sectionModels')"
    />

    <div
      v-if="editingData.models.length === 0"
      class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 py-10"
    >
      <Box class="mb-2 h-10 w-10 stroke-1 text-gray-400" />
      <span class="text-sm font-medium text-gray-500">
        {{ $t("providerEditPage.alert.noModels") }}
      </span>
    </div>

    <div v-else class="space-y-3 md:hidden">
      <MobileCrudCard
        v-for="(model, index) in editingData.models"
        :key="index"
        :title="model.public_name || $t('providerEditPage.placeholderModelId')"
        :description="model.upstream_model_name || '-'"
      >
        <div class="space-y-3">
          <div class="space-y-1.5">
            <Label class="text-gray-700">
              {{ $t("providerEditPage.tableHeaderModelId") }}
            </Label>
            <Input
              v-model="model.public_name"
              :placeholder="$t('providerEditPage.placeholderModelId')"
              class="font-mono text-sm"
            />
          </div>

          <div class="space-y-1.5">
            <Label :for="`provider-model-billing-${index}`" class="text-gray-700">
              {{ $t("modelBilling.label") }}
            </Label>
            <Select v-model="model.billing_mode">
              <SelectTrigger :id="`provider-model-billing-${index}`" class="w-full">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                  {{ $t(`modelBilling.mode.${mode}`) }}
                </SelectItem>
              </SelectContent>
            </Select>
            <p class="text-xs leading-5 text-gray-500">
              {{ $t("modelBilling.futureOnlyHelp") }}
            </p>
            <ModelBillingStatus
              v-if="model.billing_readiness && model.persisted_billing_mode === model.billing_mode"
              :billing-mode="model.billing_mode"
              :readiness="model.billing_readiness"
            />
          </div>

          <div class="space-y-1.5">
            <Label class="text-gray-700">
              {{ $t("providerEditPage.tableHeaderMappedModelId") }}
            </Label>
            <Input
              :model-value="model.upstream_model_name ?? ''"
              :placeholder="$t('providerEditPage.placeholderMappedModelId')"
              class="font-mono text-sm"
              @update:model-value="
                (v: string | number) => (model.upstream_model_name = String(v).trim() || null)
              "
            />
          </div>

          <div class="flex items-center justify-between rounded-lg border border-gray-200 p-3.5">
            <Label class="cursor-pointer text-gray-700">
              {{ $t("providerEditPage.labelEnabled") }}
            </Label>
            <Checkbox v-model="model.is_enabled" />
          </div>

          <div class="rounded-lg border border-gray-200 px-3.5 py-3">
            <div class="flex flex-wrap items-center gap-2">
              <span class="text-xs font-medium text-gray-600">
                {{ $t("providerEditPage.modelSourceConfig.title") }}
              </span>
              <Badge variant="secondary" class="font-mono text-[11px]">
                {{ model.source_config?.source_selection_mode || "INHERIT_ALL" }}
              </Badge>
              <span class="font-mono text-xs text-gray-500">
                {{ model.source_config?.declared_source_count ?? 0 }}
              </span>
              <Badge
                v-if="model.source_config?.warnings.length"
                variant="outline"
                class="font-mono text-[11px] text-gray-600"
              >
                {{ $t("providerEditPage.modelSourceConfig.warningCount", { count: model.source_config.warnings.length }) }}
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
          <Badge variant="secondary" class="font-mono text-xs">
            {{ model.id ? "saved" : "draft" }}
          </Badge>
        </template>

        <template #actions>
          <div class="grid grid-cols-1 gap-2 min-[360px]:grid-cols-2">
            <Button
              variant="default"
              size="sm"
              class="w-full"
              @click="handleSaveSingleModel(index)"
            >
              {{
                $t("common.save")
              }}
            </Button>
            <Button
              variant="outline"
              size="sm"
              class="w-full"
              :title="model.checkMessage"
              @click="emit('checkSingle', index)"
            >
              <Loader2
                v-if="model.checkStatus === 'checking'"
                class="h-4 w-4 animate-spin text-blue-500"
              />
              <AlertCircle
                v-else-if="model.checkStatus === 'error'"
                class="h-4 w-4 text-red-500"
              />
              <Check
                v-else-if="model.checkStatus === 'success'"
                class="h-4 w-4 text-green-500"
              />
              <Check v-else class="h-4 w-4" />
            </Button>
            <Button
              v-if="model.id"
              variant="outline"
              size="sm"
              class="w-full"
              @click="openQuickPublish(index)"
            >
              <RadioTower class="mr-1.5 h-4 w-4" />
              {{ $t("lifecycle.quickPublish.action") }}
            </Button>
            <Button
              v-if="model.id"
              variant="outline"
              size="sm"
              class="w-full"
              @click="handleOpenModelEditSheet(model.id)"
            >
              <Edit2 class="mr-1.5 h-4 w-4" />
              {{ $t("common.edit") }}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              class="w-full text-red-600 hover:bg-red-50 hover:text-red-700"
              @click="handleDeleteModel(index)"
            >
              <Trash2 class="mr-1.5 h-4 w-4" />
              {{ $t("common.delete") }}
            </Button>
          </div>
        </template>
      </MobileCrudCard>
    </div>

    <div class="hidden overflow-hidden rounded-lg border border-gray-200 md:block">
      <div
        class="grid grid-cols-[1fr_1fr_1fr_2fr_auto_auto] items-center gap-4 border-b border-gray-200 bg-gray-50/80 px-4 py-3"
      >
        <span class="text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("providerEditPage.tableHeaderModelId") }}
        </span>
        <span class="text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("providerEditPage.tableHeaderMappedModelId") }}
        </span>
        <span class="text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("modelBilling.label") }}
        </span>
        <span class="text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("providerEditPage.modelSourceConfig.title") }}
        </span>
        <span class="text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("providerEditPage.labelEnabled") }}
        </span>
        <span class="text-right text-xs font-medium uppercase tracking-wider text-gray-500">
          {{ $t("common.actions") }}
        </span>
      </div>

      <div
        v-for="(model, index) in editingData.models"
        :key="`desktop-${index}`"
        class="grid grid-cols-[1fr_1fr_1fr_2fr_auto_auto] items-center gap-4 border-b border-gray-100 px-4 py-3 last:border-0 transition-colors hover:bg-gray-50/50"
      >
        <Input
          v-model="model.public_name"
          :placeholder="$t('providerEditPage.placeholderModelId')"
          class="h-8 font-mono text-sm"
        />
        <Input
          :model-value="model.upstream_model_name ?? ''"
          :placeholder="$t('providerEditPage.placeholderMappedModelId')"
          class="h-8 font-mono text-sm"
          @update:model-value="
            (v: string | number) => (model.upstream_model_name = String(v).trim() || null)
          "
        />
        <div class="space-y-2">
          <Select v-model="model.billing_mode">
            <SelectTrigger
              class="h-8 w-full"
              :aria-label="$t('modelBilling.label')"
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem v-for="mode in MODEL_BILLING_MODES" :key="mode" :value="mode">
                {{ $t(`modelBilling.mode.${mode}`) }}
              </SelectItem>
            </SelectContent>
          </Select>
          <ModelBillingStatus
            v-if="model.billing_readiness && model.persisted_billing_mode === model.billing_mode"
            :billing-mode="model.billing_mode"
            :readiness="model.billing_readiness"
          />
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <Badge variant="secondary" class="font-mono text-[11px]">
            {{ model.source_config?.source_selection_mode || "INHERIT_ALL" }}
          </Badge>
          <span class="font-mono text-xs text-gray-500">
            {{ model.source_config?.declared_source_count ?? 0 }}
          </span>
          <Badge
            v-if="model.source_config?.warnings.length"
            variant="outline"
            class="font-mono text-[11px] text-gray-600"
          >
            {{ $t("providerEditPage.modelSourceConfig.warningCount", { count: model.source_config.warnings.length }) }}
          </Badge>
          <ProviderModelLogicalLinks
            v-if="model.id"
            class="mt-1 w-full"
            :model-id="model.id"
            :logical-models="logicalModelStore.items"
            :loading="logicalModelStore.loading"
            :error="logicalModelStore.error"
          />
        </div>
        <div class="flex items-center justify-start">
          <Checkbox v-model="model.is_enabled" />
        </div>
        <div class="flex items-center justify-end space-x-1">
          <Button variant="default" size="sm" class="h-8" @click="handleSaveSingleModel(index)">
            {{
              $t("common.save")
            }}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            class="h-8 px-2 text-gray-600"
            :title="model.checkMessage"
            @click="emit('checkSingle', index)"
          >
            <Loader2
              v-if="model.checkStatus === 'checking'"
              class="h-4 w-4 animate-spin text-blue-500"
            />
            <AlertCircle
              v-else-if="model.checkStatus === 'error'"
              class="h-4 w-4 text-red-500"
            />
            <Check
              v-else-if="model.checkStatus === 'success'"
              class="h-4 w-4 text-green-500"
            />
            <Check v-else class="h-4 w-4" />
          </Button>
          <Button
            v-if="model.id"
            variant="ghost"
            size="sm"
            class="h-8 px-2 text-gray-600"
            :aria-label="$t('lifecycle.quickPublish.action')"
            @click="openQuickPublish(index)"
          >
            <RadioTower class="h-4 w-4" />
          </Button>
          <Button
            v-if="model.id"
            variant="ghost"
            size="sm"
            class="h-8 px-2 text-gray-600"
            @click="handleOpenModelEditSheet(model.id)"
          >
            <Edit2 class="h-4 w-4" />
          </Button>
          <Button
            variant="ghost"
            size="sm"
            class="h-8 px-2 text-gray-400 hover:text-red-600"
            @click="handleDeleteModel(index)"
          >
            <Trash2 class="h-4 w-4" />
          </Button>
        </div>
      </div>
    </div>

    <div class="flex flex-col gap-2 border-t border-gray-100 pt-2 sm:flex-row sm:items-center">
      <Button variant="outline" size="sm" class="w-full sm:w-auto" @click="addModel">
        <Plus class="mr-1.5 h-4 w-4" />
        {{ $t("providerEditPage.buttonAddModel") }}
      </Button>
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
import type { ModelDetailResponse } from "@/services/types";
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
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { MODEL_BILLING_MODES } from "@/pages/model/composables/modelBillingViewModel";
import {
  Check,
  Box,
  Loader2,
  AlertCircle,
  Edit2,
  Trash2,
  Plus,
  RadioTower,
} from "lucide-vue-next";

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

const applyReloadedModel = (
  model: EditingProviderData["models"][number],
  detail: ModelDetailResponse,
) => {
  Object.assign(model, {
    revision: detail.model.revision,
    public_name: detail.model.public_name,
    upstream_model_name: detail.model.upstream_model_name,
    model_kind: detail.model.model_kind,
    billing_mode: detail.model.billing_mode,
    persisted_billing_mode: detail.model.billing_mode,
    billing_readiness: detail.billing_readiness,
    source_config: detail.source_config,
    is_enabled: detail.model.is_enabled,
    is_direct_access_enabled: detail.model.direct_access_enabled,
  });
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

const handleSaveSingleModel = async (index: number) => {
  const data = editingData.value;
  if (!data.id) {
    toastController.warn($t("providerEditPage.alert.providerNotSavedForModel"));
    return;
  }

  const modelItem = data.models[index];
  if (!modelItem.public_name.trim()) {
    toastController.warn(
      $t("providerEditPage.alert.modelIdRequiredWithIndex", {
        index: index + 1,
      }),
    );
    return;
  }

  const payload = {
    expected_revision: modelItem.revision,
    public_name: modelItem.public_name.trim(),
    upstream_model_name:
      modelItem.upstream_model_name?.trim() || modelItem.public_name.trim(),
    billing_mode: modelItem.billing_mode,
    is_enabled: modelItem.is_enabled,
    direct_access_enabled: modelItem.is_direct_access_enabled,
  };

  try {
    if (!modelItem.id) {
      toastController.warn($t("providerEditPage.alert.providerNotSavedForModel"));
      return;
    }
    await modelService.updateModel(modelItem.id, payload);
    const detail = await modelService.getModelDetail(modelItem.id);
    applyReloadedModel(modelItem, detail);
    toastController.success($t("providerEditPage.alert.modelUpdateSuccess"));
    modelItem.isEditing = false;
  } catch (error) {
    console.error("Failed to save model:", error);
    toastController.error(
      $t("providerEditPage.alert.saveModelFailed", {
        error: (error as Error).message || $t("common.unknownError"),
      }),
    );
  }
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
