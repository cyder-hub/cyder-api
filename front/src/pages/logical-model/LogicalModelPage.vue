<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { Boxes, Plus, RotateCcw, Search, X } from "lucide-vue-next";

import CatalogViewTabs from "@/components/catalog/CatalogViewTabs.vue";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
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
const statusFilter = ref<"ALL" | "ENABLED" | "DISABLED">("ALL");
const policyFilter = ref<"ALL" | "FOLLOW_TARGET" | "ALLOW_ONLY">("ALL");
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

const isInitialLoading = computed(
  () => logicalModelStore.loading && logicalModelStore.items.length === 0,
);

const hasActiveFilters = computed(
  () =>
    query.value.trim().length > 0 ||
    statusFilter.value !== "ALL" ||
    policyFilter.value !== "ALL",
);

const filteredItems = computed(() =>
  pageState.value.items.filter((item) => {
    if (statusFilter.value === "ENABLED" && !item.is_enabled) return false;
    if (statusFilter.value === "DISABLED" && item.is_enabled) return false;
    if (policyFilter.value !== "ALL" && item.capability_policy.mode !== policyFilter.value) {
      return false;
    }
    return true;
  }),
);

function resetFilters(): void {
  query.value = "";
  statusFilter.value = "ALL";
  policyFilter.value = "ALL";
}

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
    :loading="isInitialLoading"
    :error="logicalModelStore.error"
    :empty="!isInitialLoading && pageState.isPageEmpty"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <CatalogViewTabs model-value="logical">
        <template #actions>
          <Button variant="default" class="w-full sm:w-auto" @click="openCreate">
            <Plus class="h-4 w-4" />{{ $t("logicalModelPage.actions.create") }}
          </Button>
        </template>
      </CatalogViewTabs>
    </template>

    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-16" />
          <Skeleton class="ml-auto h-3.5 w-16" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 6" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-32" />
            <div class="space-y-1.5">
              <Skeleton class="h-3.5 w-24" />
              <Skeleton class="h-3 w-28" />
            </div>
            <Skeleton class="h-5 w-24 rounded-md" />
            <Skeleton class="h-5 w-20 rounded-md" />
            <Skeleton class="h-5 w-16 rounded-full" />
            <Skeleton class="ml-auto h-7 w-24" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700">
        {{ $t("logicalModelPage.loadFailed", { error: pageError }) }}
      </div>
    </template>
    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-center text-gray-500">
        <Boxes class="mb-3 h-10 w-10 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("logicalModelPage.noData") }}</p>
      </div>
    </template>

    <div
      v-if="!pageState.isPageEmpty"
      class="rounded-xl border border-gray-200/80 bg-white p-3"
    >
      <div class="flex flex-col gap-2.5 sm:flex-row sm:items-center">
        <div class="relative min-w-0 flex-1">
          <Search class="pointer-events-none absolute top-1/2 left-3 h-3.5 w-3.5 -translate-y-1/2 text-gray-400" />
          <Input
            v-model="query"
            :placeholder="$t('logicalModelPage.searchPlaceholder')"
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
        <div class="flex flex-wrap items-center gap-2">
          <Select v-model="policyFilter">
            <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm sm:w-44">
              <SelectValue :placeholder="$t('logicalModelPage.policy.label')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ $t("logicalModelPage.filters.allPolicies") }}</SelectItem>
              <SelectItem value="FOLLOW_TARGET">{{ $t("logicalModelPage.policy.FOLLOW_TARGET") }}</SelectItem>
              <SelectItem value="ALLOW_ONLY">{{ $t("logicalModelPage.policy.ALLOW_ONLY") }}</SelectItem>
            </SelectContent>
          </Select>
          <Select v-model="statusFilter">
            <SelectTrigger class="h-9 w-full bg-gray-50/50 text-sm sm:w-36">
              <SelectValue :placeholder="$t('logicalModelPage.table.status')" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ $t("logicalModelPage.filters.allStatuses") }}</SelectItem>
              <SelectItem value="ENABLED">{{ $t("common.enabled") }}</SelectItem>
              <SelectItem value="DISABLED">{{ $t("common.disabled") }}</SelectItem>
            </SelectContent>
          </Select>
          <Button
            v-if="hasActiveFilters"
            type="button"
            variant="ghost"
            size="sm"
            class="h-9 gap-1.5 text-xs text-gray-600 hover:text-gray-900"
            @click="resetFilters"
          >
            <RotateCcw class="h-3.5 w-3.5" />
            {{ $t("logicalModelPage.filters.reset") }}
          </Button>
          <span class="ml-auto hidden text-xs tabular-nums text-gray-500 sm:inline">
            {{ $t("logicalModelPage.summaryCount", { shown: filteredItems.length, total: logicalModelStore.items.length }) }}
          </span>
        </div>
      </div>
    </div>

    <template v-if="!isInitialLoading && !logicalModelStore.error && !pageState.isPageEmpty">
      <div
        v-if="!filteredItems.length"
        class="flex flex-col items-center justify-center gap-3 rounded-xl border border-dashed border-gray-200 bg-white py-16 text-gray-500"
      >
        <Search class="h-9 w-9 stroke-1 text-gray-400" />
        <p class="text-sm font-medium">{{ $t("logicalModelPage.noSearchResults") }}</p>
        <Button variant="outline" size="sm" @click="resetFilters">
          <RotateCcw class="h-3.5 w-3.5" />
          {{ $t("logicalModelPage.filters.reset") }}
        </Button>
      </div>
      <template v-else>
        <LogicalModelCards
          class="md:hidden"
          :class="{ 'opacity-60 transition-opacity': logicalModelStore.loading }"
          :items="filteredItems"
          :models="logicalModelStore.models"
          :busy-id="busyId"
          @availability="availability.openDrawer"
          @edit="openEdit"
        />
        <LogicalModelTable
          class="hidden md:block"
          :class="{ 'opacity-60 transition-opacity': logicalModelStore.loading }"
          :items="filteredItems"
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
