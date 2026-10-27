<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Boxes, Loader2, Plus, Search } from "lucide-vue-next";

import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAppI18n } from "@/i18n";
import * as logicalModelService from "@/services/logicalModels";
import { toastController } from "@/services/uiFeedback";
import { listUserKeyOptions } from "@/services/users";
import type { LogicalModelDetail } from "@/services/types";
import type { UserKeyOption } from "@/services/types/users";
import { useAuthStore } from "@/store/authStore";
import { mayPerformUserOperation } from "@/router/management-permissions";
import LogicalAvailabilityDrawer from "./components/LogicalAvailabilityDrawer.vue";
import LogicalModelCards from "./components/LogicalModelCards.vue";
import LogicalModelFormDrawer from "./components/LogicalModelFormDrawer.vue";
import LogicalModelTable from "./components/LogicalModelTable.vue";
import { normalizeLogicalModelError } from "./composables/logicalModelErrors";
import {
  buildLogicalModelPayload,
  createLogicalModelFormDraft,
  validateLogicalModelForm,
  type LogicalModelFormDraft,
  type LogicalModelFormMode,
} from "./composables/logicalModelForm";
import { useLogicalModelAvailability } from "./composables/useLogicalModelAvailability";
import { useLogicalModelList } from "./composables/useLogicalModelList";

const { t } = useAppI18n();
const auth = useAuthStore();
const canSelectKey = computed(() => mayPerformUserOperation(auth.subject, "USER_MANAGEMENT"));
const apiKeys = ref<UserKeyOption[]>([]);
const apiKeysLoading = ref(false);
const apiKeysError = ref<string | null>(null);
let apiKeysController: AbortController | null = null;
const { logicalModelStore, query, pageState, loadList, loadTargets } = useLogicalModelList();
const formOpen = ref(false);
const formMode = ref<LogicalModelFormMode>("create");
const formDraft = ref<LogicalModelFormDraft>(createLogicalModelFormDraft());
const formDetail = ref<LogicalModelDetail | null>(null);
const formSaving = ref(false);
const formServerError = ref<string | null>(null);
const busyId = ref<number | null>(null);
const formErrors = computed(() => validateLogicalModelForm(formDraft.value, formMode.value));
const availability = useLogicalModelAvailability(() =>
  t("logicalModelPage.availability.loadFailed"),
  () => canSelectKey.value,
);

function loadApiKeys(): void {
  if (!canSelectKey.value) return;
  apiKeysController?.abort();
  const controller = new AbortController();
  apiKeysController = controller;
  apiKeysLoading.value = true;
  apiKeysError.value = null;
  void listUserKeyOptions(controller.signal)
    .then((options) => { if (!controller.signal.aborted) apiKeys.value = options; })
    .catch(() => {
      if (!controller.signal.aborted) {
        apiKeys.value = [];
        apiKeysError.value = t("logicalModelPage.availability.apiKeysLoadFailed");
      }
    })
    .finally(() => { if (!controller.signal.aborted) apiKeysLoading.value = false; });
}
watch(availability.open, (open) => {
  if (open) loadApiKeys();
  else {
    apiKeysController?.abort();
    apiKeysLoading.value = false;
  }
}, { immediate: true });
onBeforeUnmount(() => apiKeysController?.abort());

function openCreate(): void {
  formMode.value = "create";
  formDraft.value = createLogicalModelFormDraft();
  formDetail.value = null;
  formServerError.value = null;
  formOpen.value = true;
  if (logicalModelStore.models.length === 0) void loadTargets();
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
    await loadTargets();
  } catch (error) {
    toastController.error(
      t("logicalModelPage.messages.loadDetailFailed"),
      normalizeLogicalModelError(error).message,
    );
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

async function submitForm(): Promise<void> {
  if (Object.keys(formErrors.value).length || formSaving.value) return;
  formSaving.value = true;
  formServerError.value = null;
  let saved = false;
  try {
    if (formMode.value === "create") {
      await logicalModelService.createLogicalModel(
        buildLogicalModelPayload(formDraft.value, "create"),
      );
      toastController.success(t("logicalModelPage.messages.created"));
    } else {
      const id = formDetail.value?.id;
      if (!id) throw new Error("Logical Model detail is missing");
      await logicalModelService.updateLogicalModel(
        id,
        buildLogicalModelPayload(formDraft.value, "edit"),
      );
      toastController.success(t("logicalModelPage.messages.updated"));
    }
    await loadList();
    saved = true;
  } catch (error) {
    const normalized = normalizeLogicalModelError(
      error,
      t("logicalModelPage.messages.saveFailed"),
    );
    if (normalized.revisionConflict && formDetail.value) {
      const latest = await logicalModelService.getLogicalModel(formDetail.value.id);
      formDetail.value = latest;
      formDraft.value = createLogicalModelFormDraft(latest);
      formServerError.value = t("logicalModelPage.messages.revisionConflict", {
        expected: normalized.revisionConflict.expected,
        actual: normalized.revisionConflict.actual,
      });
    } else if (normalized.nameConflict) {
      formServerError.value = t("logicalModelPage.messages.nameConflict", {
        name: normalized.nameConflict,
      });
    } else {
      formServerError.value = normalized.message;
    }
  } finally {
    formSaving.value = false;
  }
  if (saved) closeForm();
}
</script>

<template>
  <CrudPageLayout
    :title="$t('logicalModelPage.title')"
    :loading="logicalModelStore.loading && logicalModelStore.items.length === 0"
    :error="logicalModelStore.error"
    :empty="pageState.isPageEmpty"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation><CatalogViewTabs model-value="logical" /></template>
    <template #actions>
      <Button variant="outline" class="w-full sm:w-auto" @click="openCreate">
        <Plus class="mr-1.5 h-4 w-4" />{{ $t("logicalModelPage.actions.create") }}
      </Button>
    </template>
    <template #loading>
      <div class="flex items-center justify-center py-16 text-gray-400">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        <span class="text-sm">{{ $t("logicalModelPage.loading") }}</span>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div class="rounded-lg border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700">
        {{ $t("logicalModelPage.loadFailed", { error: pageError }) }}
      </div>
    </template>
    <template #empty>
      <div class="flex flex-col items-center justify-center py-20 text-center text-gray-500">
        <Boxes class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("logicalModelPage.noData") }}</p>
      </div>
    </template>

    <div class="relative w-full sm:max-w-sm">
      <Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" />
      <Input v-model="query" :placeholder="$t('logicalModelPage.searchPlaceholder')" class="pl-9" />
    </div>
    <template v-if="!logicalModelStore.error && !pageState.isPageEmpty">
      <div v-if="pageState.isSearchEmpty" class="flex flex-col items-center justify-center py-16 text-gray-500">
        <Search class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("logicalModelPage.noSearchResults") }}</p>
      </div>
      <template v-else>
        <LogicalModelCards
          class="md:hidden"
          :items="pageState.items"
          :models="logicalModelStore.models"
          :busy-id="busyId"
          @availability="availability.openDrawer"
          @edit="openEdit"
        />
        <LogicalModelTable
          class="hidden md:block"
          :items="pageState.items"
          :models="logicalModelStore.models"
          :busy-id="busyId"
          @availability="availability.openDrawer"
          @edit="openEdit"
        />
      </template>
    </template>

    <template #modals>
      <LogicalAvailabilityDrawer
        :can-select-key="canSelectKey"
        :open="availability.open.value"
        :api-key-id="availability.apiKeyId.value"
        :api-keys="apiKeys"
        :api-keys-loading="apiKeysLoading"
        :api-keys-error="apiKeysError"
        :data="availability.data.value"
        :loading="availability.loading.value"
        :stale="availability.stale.value"
        :error="availability.error.value"
        @close="availability.closeDrawer"
        @retry="availability.load"
        @retry-api-keys="loadApiKeys"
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
    </template>
  </CrudPageLayout>
</template>
