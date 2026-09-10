<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { Boxes, Loader2, Plus, RefreshCcw, Search } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAppI18n } from "@/i18n";
import { useApiKeyStore } from "@/store/apiKeyStore";
import * as logicalModelService from "@/services/logicalModels";
import type { LogicalModelDetail } from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import LifecycleImpactDialog from "@/components/lifecycle/LifecycleImpactDialog.vue";
import PublicNameImpactDialog from "@/components/lifecycle/PublicNameImpactDialog.vue";
import LogicalTargetSwitchDialog from "@/components/lifecycle/LogicalTargetSwitchDialog.vue";
import { useLifecycleDialog } from "@/composables/useLifecycleDialog";
import { useLifecycleStoreRefresh } from "@/composables/useLifecycleStoreRefresh";
import { usePublicNameDialog } from "@/composables/usePublicNameDialog";
import LogicalModelCards from "./components/LogicalModelCards.vue";
import LogicalAvailabilityDrawer from "./components/LogicalAvailabilityDrawer.vue";
import LogicalModelFormDrawer from "./components/LogicalModelFormDrawer.vue";
import LogicalModelRenameDialog from "./components/LogicalModelRenameDialog.vue";
import LogicalPublicNameRegistryPanel from "./components/LogicalPublicNameRegistryPanel.vue";
import LogicalModelTable from "./components/LogicalModelTable.vue";
import { normalizeLogicalModelError } from "./composables/logicalModelErrors";
import {
  buildLogicalModelPayload,
  createLogicalModelFormDraft,
  validateLogicalModelForm,
  type LogicalModelFormDraft,
  type LogicalModelFormMode,
} from "./composables/logicalModelForm";
import { useLogicalModelList } from "./composables/useLogicalModelList";
import { useLogicalModelAvailability } from "./composables/useLogicalModelAvailability";

const { t } = useAppI18n();
const apiKeyStore = useApiKeyStore();
const {
  logicalModelStore,
  query,
  pageState,
  loadList,
  loadTargets,
  refresh,
} = useLogicalModelList();

const formOpen = ref(false);
const formMode = ref<LogicalModelFormMode>("create");
const formDraft = ref<LogicalModelFormDraft>(createLogicalModelFormDraft());
const formDetail = ref<LogicalModelDetail | null>(null);
const formSaving = ref(false);
const formServerError = ref<string | null>(null);
const busyId = ref<number | null>(null);
const registry = ref<Awaited<ReturnType<typeof logicalModelService.getLogicalPublicNameRegistry>> | null>(null);
const registryLoading = ref(false);
const registryError = ref<string | null>(null);
const renameOpen = ref(false);
const renameDetail = ref<LogicalModelDetail | null>(null);
const renameName = ref("");
const renameExpectedRevision = ref(0);
const switchOpen = ref(false);
const switchDetail = ref<LogicalModelDetail | null>(null);
const { refreshLifecycleStores } = useLifecycleStoreRefresh();
const lifecycle = useLifecycleDialog(refreshLifecycleStores);
const availability = useLogicalModelAvailability(() =>
  t("logicalModelPage.availability.loadFailed"),
);

watch(
  availability.open,
  (open) => {
    if (open) void apiKeyStore.fetchApiKeys().catch(() => undefined);
  },
  { immediate: true },
);
async function loadRegistry(): Promise<void> {
  registryLoading.value = true;
  registryError.value = null;
  try {
    registry.value = await logicalModelService.getLogicalPublicNameRegistry();
  } catch (error) {
    registryError.value = normalizeLogicalModelError(
      error,
      t("logicalModelPage.registry.loadFailed"),
    ).message;
  } finally {
    registryLoading.value = false;
  }
}

async function refreshPublicNameState(): Promise<void> {
  await Promise.all([loadList(), loadRegistry(), refreshLifecycleStores()]);
}

async function refreshAll(): Promise<void> {
  await Promise.all([refresh(), loadRegistry()]);
}

const publicNameDialog = usePublicNameDialog(refreshPublicNameState);
const lifecycleDanger = computed(() =>
  lifecycle.mutation.preview.value?.projection.operation.startsWith("DELETE") ?? false,
);
const formErrors = computed(() =>
  validateLogicalModelForm(formDraft.value, formMode.value),
);

function openCreate(): void {
  formMode.value = "create";
  formDraft.value = createLogicalModelFormDraft();
  formDetail.value = null;
  formServerError.value = null;
  formOpen.value = true;
  if (logicalModelStore.models.length === 0 && !logicalModelStore.targetsLoading) {
    void loadTargets();
  }
}

async function openEdit(id: number): Promise<void> {
  busyId.value = id;
  try {
    const detail = await logicalModelService.getLogicalModel(id);
    formMode.value = "edit";
    formDetail.value = detail;
    formDraft.value = createLogicalModelFormDraft(detail);
    formServerError.value = null;
    formOpen.value = true;
  } catch (error) {
    const normalized = normalizeLogicalModelError(
      error,
      t("logicalModelPage.messages.loadDetailFailed"),
    );
    toastController.error(t("logicalModelPage.messages.loadDetailFailed"), normalized.message);
  } finally {
    busyId.value = null;
  }
}

function closeForm(): void {
  if (formSaving.value) return;
  formOpen.value = false;
  formDetail.value = null;
  formServerError.value = null;
}

async function handleRevisionConflict(
  id: number,
  expected: number,
  actual: number,
): Promise<void> {
  const latest = await logicalModelService.getLogicalModel(id);
  formDetail.value = latest;
  formDraft.value = createLogicalModelFormDraft(latest);
  formServerError.value = t("logicalModelPage.messages.revisionConflict", {
    expected,
    actual,
  });
  await loadList();
}

async function handleCommittedRuntimeFailure(id: number, revision: number): Promise<void> {
  formOpen.value = false;
  formDetail.value = null;
  formServerError.value = null;
  toastController.warn(
    t("logicalModelPage.messages.committedTitle"),
    t("logicalModelPage.messages.committedDescription", { id, revision }),
  );
  await Promise.all([loadList(), loadTargets()]);
}

async function submitForm(): Promise<void> {
  if (Object.keys(formErrors.value).length > 0 || formSaving.value) return;
  formSaving.value = true;
  formServerError.value = null;
  try {
    if (formMode.value === "create") {
      await logicalModelService.createLogicalModel(
        buildLogicalModelPayload(formDraft.value, "create"),
      );
      toastController.success(t("logicalModelPage.messages.created"));
    } else {
      const id = formDetail.value?.logical_model.id;
      if (!id) throw new Error("Logical Model detail is missing");
      await logicalModelService.updateLogicalModel(
        id,
        buildLogicalModelPayload(formDraft.value, "edit"),
      );
      toastController.success(t("logicalModelPage.messages.updated"));
    }
    formOpen.value = false;
    formDetail.value = null;
    formServerError.value = null;
    await loadList();
  } catch (error) {
    const normalized = normalizeLogicalModelError(
      error,
      t("logicalModelPage.messages.saveFailed"),
    );
    if (normalized.committedRuntimeFailure) {
      await handleCommittedRuntimeFailure(
        normalized.committedRuntimeFailure.id,
        normalized.committedRuntimeFailure.revision,
      );
      return;
    }
    if (normalized.revisionConflict) {
      try {
        await handleRevisionConflict(
          normalized.revisionConflict.logicalModelId,
          normalized.revisionConflict.expected,
          normalized.revisionConflict.actual,
        );
      } catch (reloadError) {
        formServerError.value = normalizeLogicalModelError(
          reloadError,
          t("logicalModelPage.messages.reloadFailed"),
        ).message;
      }
      return;
    }
    if (normalized.nameConflict) {
      formServerError.value = t("logicalModelPage.messages.nameConflict", {
        name: normalized.nameConflict,
      });
      return;
    }
    formServerError.value = normalized.message;
  } finally {
    formSaving.value = false;
  }
}

function openRename(item: LogicalModelDetail): void {
  renameDetail.value = item;
  renameOpen.value = true;
}

async function reviewRename(name: string): Promise<void> {
  const id = renameDetail.value?.logical_model.id;
  if (!id) return;
  renameName.value = name;
  renameOpen.value = false;
  await publicNameDialog.show({
    title: t("logicalModelPage.rename.impactTitle", { name }),
    description: t("logicalModelPage.rename.impactDescription"),
    confirmLabel: t("logicalModelPage.rename.confirm"),
    classification: "DESTRUCTIVE",
    preview: async () => {
      const current = await logicalModelService.getLogicalModel(id);
      renameDetail.value = current;
      renameExpectedRevision.value = current.logical_model.revision;
      return logicalModelService.previewLogicalModelRename(id, {
        public_name: renameName.value,
        expected_revision: renameExpectedRevision.value,
      });
    },
    apply: (preview) =>
      logicalModelService.applyLogicalModelRename(id, {
        public_name: renameName.value,
        expected_revision: renameExpectedRevision.value,
        contract_version: preview.impact.contract_version,
        state_fingerprint: preview.state_fingerprint,
      }),
    onApplied: () => {
      toastController.success(t("logicalModelPage.rename.success", { name }));
      renameDetail.value = null;
    },
    onCommitted: () => {
      toastController.warn(
        t("publicNameImpact.committedTitle"),
        t("publicNameImpact.committedDescription"),
      );
    },
  });
}

onMounted(() => {
  void loadRegistry();
});

function openTargetSwitch(item: LogicalModelDetail): void {
  switchDetail.value = item;
  switchOpen.value = true;
  if (logicalModelStore.models.length === 0 && !logicalModelStore.targetsLoading) {
    void loadTargets();
  }
}

async function previewTargetSwitch(targetModelId: number): Promise<void> {
  const detail = switchDetail.value;
  if (!detail) return;
  switchOpen.value = false;
  await lifecycle.show({
    title: t("lifecycle.switch.title", { name: detail.logical_model.public_name }),
    description: t("lifecycle.switch.description"),
    confirmLabel: t("lifecycle.switch.confirm"),
    preview: () =>
      logicalModelService.previewCurrentLogicalModelTargetSwitch(
        detail.logical_model.id,
        targetModelId,
      ),
    apply: (preview) =>
      logicalModelService.applyPreviewedLogicalModelTargetSwitch(
        detail.logical_model.id,
        targetModelId,
        preview,
      ),
    onApplied: () => {
      toastController.success(
        t("lifecycle.switch.success", { name: detail.logical_model.public_name }),
      );
      switchDetail.value = null;
    },
  });
}

async function deleteLogicalModel(item: LogicalModelDetail): Promise<void> {
  await lifecycle.show({
    title: t("lifecycle.deleteLogical.title", { name: item.logical_model.public_name }),
    description: t("lifecycle.deleteLogical.description"),
    confirmLabel: t("lifecycle.deleteLogical.confirm"),
    preview: () =>
      logicalModelService.previewLogicalModelDeletion(item.logical_model.id),
    apply: (preview) =>
      logicalModelService.applyLogicalModelDeletion(item.logical_model.id, {
        contract_version: preview.projection.contract_version,
        state_fingerprint: preview.state_fingerprint,
      }),
    onApplied: () => {
      toastController.success(
        t("lifecycle.deleteLogical.success", { name: item.logical_model.public_name }),
      );
    },
  });
}
</script>

<template>
  <CrudPageLayout
    :title="$t('logicalModelPage.title')"
    :description="$t('logicalModelPage.description')"
    :help="$t('logicalModelPage.help')"
    :help-label="$t('logicalModelPage.helpLabel')"
    :loading="logicalModelStore.loading && logicalModelStore.items.length === 0"
    :error="logicalModelStore.error"
    :empty="pageState.isPageEmpty"
    content-class="space-y-4"
  >
    <template #actions>
      <Button variant="outline" class="w-full sm:w-auto" @click="refreshAll">
        <RefreshCcw class="mr-1.5 h-4 w-4" />
        {{ $t("common.refresh") }}
      </Button>
      <Button variant="outline" class="w-full sm:w-auto" @click="openCreate">
        <Plus class="mr-1.5 h-4 w-4" />
        {{ $t("logicalModelPage.actions.create") }}
      </Button>
    </template>

    <template #loading>
      <div class="flex items-center justify-center py-16 text-gray-400">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        <span class="text-sm">{{ $t("logicalModelPage.loading") }}</span>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700">
        {{ $t("logicalModelPage.loadFailed", { error: pageError }) }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center py-20 text-center text-gray-500">
        <Boxes class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("logicalModelPage.noData") }}</p>
        <Button variant="outline" class="mt-4" @click="openCreate">
          <Plus class="mr-1.5 h-4 w-4" />
          {{ $t("logicalModelPage.actions.create") }}
        </Button>
      </div>
    </template>

    <LogicalPublicNameRegistryPanel
      :report="registry"
      :loading="registryLoading"
      :error="registryError"
      @refresh="loadRegistry"
    />

    <div class="relative">
      <Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" />
      <Input
        v-model="query"
        :placeholder="$t('logicalModelPage.searchPlaceholder')"
        class="pl-9"
      />
      <Loader2
        v-if="logicalModelStore.loading"
        class="absolute right-3 top-1/2 h-4 w-4 -translate-y-1/2 animate-spin text-gray-400"
      />
    </div>

    <div
      v-if="pageState.isSearchEmpty"
      class="flex flex-col items-center justify-center rounded-xl border border-gray-200 bg-white py-16 text-center text-gray-500"
    >
      <Search class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
      <p class="text-sm font-medium">{{ $t("logicalModelPage.noSearchResults") }}</p>
    </div>

    <template v-else>
      <LogicalModelCards
        class="md:hidden"
        :items="pageState.items"
        :busy-id="busyId"
        @availability="availability.openDrawer"
        @edit="openEdit"
        @rename="openRename"
        @switch="openTargetSwitch"
        @delete="deleteLogicalModel"
      />
      <LogicalModelTable
        class="hidden md:block"
        :items="pageState.items"
        :busy-id="busyId"
        @availability="availability.openDrawer"
        @edit="openEdit"
        @rename="openRename"
        @switch="openTargetSwitch"
        @delete="deleteLogicalModel"
      />
    </template>

    <template #modals>
      <LogicalAvailabilityDrawer
        :open="availability.open.value"
        :api-key-id="availability.apiKeyId.value"
        :api-keys="apiKeyStore.apiKeys"
        :api-keys-loading="apiKeyStore.loading"
        :data="availability.data.value"
        :loading="availability.loading.value"
        :stale="availability.stale.value"
        :error="availability.error.value"
        @close="availability.closeDrawer"
        @retry="availability.load"
        @select-api-key="availability.selectApiKey"
      />
      <LogicalModelFormDrawer
        v-model:draft="formDraft"
        :open="formOpen"
        :mode="formMode"
        :detail="formDetail"
        :saving="formSaving"
        :server-error="formServerError"
        :target-error="logicalModelStore.targetError"
        :errors="formErrors"
        :models="logicalModelStore.models"
        :providers="logicalModelStore.providers"
        @close="closeForm"
        @submit="submitForm"
      />
      <LogicalTargetSwitchDialog
        v-model:open="switchOpen"
        :detail="switchDetail"
        :models="logicalModelStore.models"
        :providers="logicalModelStore.providers"
        @submit="previewTargetSwitch"
      />
      <LogicalModelRenameDialog
        v-model:open="renameOpen"
        :detail="renameDetail"
        @submit="reviewRename"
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
      <PublicNameImpactDialog
        :open="publicNameDialog.open.value"
        :title="publicNameDialog.intent.value?.title ?? ''"
        :description="publicNameDialog.intent.value?.description ?? ''"
        :confirm-label="publicNameDialog.intent.value?.confirmLabel ?? ''"
        :classification="publicNameDialog.intent.value?.classification"
        :preview="publicNameDialog.mutation.preview.value"
        :phase="publicNameDialog.mutation.phase.value"
        :error="publicNameDialog.mutation.error.value"
        :committed-runtime-failure="publicNameDialog.mutation.committedRuntimeFailure.value"
        :refresh-error="publicNameDialog.mutation.refreshError.value"
        @cancel="publicNameDialog.close"
        @confirm="publicNameDialog.confirm"
        @repreview="publicNameDialog.repreview"
      />
    </template>
  </CrudPageLayout>
</template>
