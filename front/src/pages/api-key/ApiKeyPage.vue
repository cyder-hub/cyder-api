<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { KeyRound, Loader2, Plus, RefreshCcw } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import StatsStrip from "@/components/StatsStrip.vue";
import { Button } from "@/components/ui/button";
import ApiKeyDetailDrawer from "./components/ApiKeyDetailDrawer.vue";
import ApiKeyEditDialog from "./components/ApiKeyEditDialog.vue";
import ApiKeySecretDialog from "./components/ApiKeySecretDialog.vue";
import ApiKeySensitiveActionDialog, {
  type ApiKeySensitiveAction,
} from "./components/ApiKeySensitiveActionDialog.vue";
import ApiKeyTable from "./components/ApiKeyTable.vue";
import { useApiKeyDetail } from "./composables/useApiKeyDetail";
import { useApiKeyGovernance } from "./composables/useApiKeyGovernance";
import { useApiKeyList } from "./composables/useApiKeyList";
import { useApiKeySecretState } from "./composables/useApiKeySecretState";
import { useAuthStore } from "@/store/authStore";
import { buildCostContextLocation } from "@/pages/cost/composables/costContextLinks";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();

const apiKeyList = useApiKeyList(t);
const secretState = useApiKeySecretState();
const apiKeyDetail = useApiKeyDetail(
  t,
  apiKeyList.runtimeById,
  secretState.revealedSecret,
  secretState.setRevealedSecret,
  secretState.selectKey,
);
const {
  apiKeys,
  runtimeById,
  loading,
  error,
  summaryCards,
  providerStore,
  modelStore,
  logicalModels,
} = apiKeyList;
const {
  detailLoading,
  selectedKeyId,
  selectedDetail,
  selectedRuntimeView,
  secretReveal,
  handleSelectKey,
  handleRevealKey,
  copySecret,
} = apiKeyDetail;

async function refreshSelected(preferredSelectedId: number | null) {
  const nextSelectedId = await apiKeyList.fetchData(preferredSelectedId);
  await apiKeyDetail.loadSelectedKey(nextSelectedId);
}

const apiKeyGovernance = useApiKeyGovernance({
  t,
  apiKeys: apiKeyList.apiKeys,
  selectedKeyId: apiKeyDetail.selectedKeyId,
  selectedDetail: apiKeyDetail.selectedDetail,
  setIssuedSecret: secretState.setIssuedSecret,
  clearRevealedSecret: secretState.closeDrawer,
  refreshList: apiKeyList.fetchData,
  refreshDetail: apiKeyDetail.loadSelectedKey,
});
const {
  showEditDialog,
  editingDetail,
  handleStartEditing,
  handleSaveSuccess,
  handleRotateKey,
  handleDeleteKey,
} = apiKeyGovernance;

function handleRefresh() {
  void refreshSelected(selectedKeyId.value);
}

function handleCreditChanged() {
  void refreshSelected(selectedKeyId.value);
}

const isDetailOpen = ref(false);
const sensitiveAction = ref<{
  action: ApiKeySensitiveAction;
  id: number;
  targetName: string;
} | null>(null);
const isSensitiveActionBusy = ref(false);
const isSensitiveActionOpen = computed({
  get: () => sensitiveAction.value !== null,
  set: (open: boolean) => {
    if (!open && !isSensitiveActionBusy.value) {
      sensitiveAction.value = null;
    }
  },
});

function onSelectKey(id: number) {
  handleSelectKey(id);
  isDetailOpen.value = true;
}

function onDetailOpenChange(open: boolean) {
  isDetailOpen.value = open;
  if (!open) {
    secretState.closeDrawer();
    if (route.query.api_key_id !== undefined) {
      const query = { ...route.query };
      delete query.api_key_id;
      void router.replace({ name: "ApiKey", query });
    }
  }
}

function linkedApiKeyId(value: unknown): number | null {
  const raw = Array.isArray(value) ? value[0] : value;
  if (typeof raw !== "string" || !/^[1-9][0-9]*$/.test(raw)) return null;
  const id = Number(raw);
  return Number.isSafeInteger(id) ? id : null;
}

async function openLinkedApiKey(value: unknown) {
  const id = linkedApiKeyId(value);
  if (id === null) return;
  await refreshSelected(id);
  if (selectedKeyId.value === id) isDetailOpen.value = true;
}

function openKeyCosts(id: number) {
  isDetailOpen.value = false;
  void router.push(buildCostContextLocation({ api_key_id: id }));
}

function openSensitiveAction(action: ApiKeySensitiveAction, id: number) {
  const target = apiKeys.value.find((item) => item.id === id);
  sensitiveAction.value = {
    action,
    id,
    targetName: target?.name ?? String(id),
  };
}

async function confirmSensitiveAction() {
  const pending = sensitiveAction.value;
  if (!pending || isSensitiveActionBusy.value) return;
  isSensitiveActionBusy.value = true;
  try {
    if (pending.action === "reveal") {
      await handleRevealKey(pending.id);
    } else if (pending.action === "rotate") {
      await handleRotateKey(pending.id);
    } else if (await handleDeleteKey(pending.id)) {
      isDetailOpen.value = false;
    }
  } finally {
    isSensitiveActionBusy.value = false;
    sensitiveAction.value = null;
  }
}

onMounted(() => {
  const linkedId = linkedApiKeyId(route.query.api_key_id);
  if (linkedId === null) void refreshSelected(selectedKeyId.value);
  else void openLinkedApiKey(route.query.api_key_id);
});

onBeforeRouteLeave(() => {
  sensitiveAction.value = null;
  secretState.leaveRoute();
});

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") {
      sensitiveAction.value = null;
      secretState.logout();
    }
  },
);

watch(
  () => route.query.api_key_id,
  (value, previous) => {
    if (value !== previous) void openLinkedApiKey(value);
  },
);
</script>

<template>
  <CrudPageLayout
    :title="t('apiKeyPage.title')"
    :loading="loading"
    :error="error"
    :empty="!apiKeys.length"
    header-class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"
    page-class="flex flex-col"
    shell-class="flex flex-col"
    content-class="flex flex-col gap-4 sm:gap-5"
  >
    <template #actions>
      <Button variant="outline" class="w-full sm:w-auto" @click="handleRefresh">
        <RefreshCcw class="mr-1.5 h-4 w-4" />
        {{ t("common.refresh") }}
      </Button>
      <Button
        variant="outline"
        class="w-full sm:w-auto"
        @click="handleStartEditing()"
      >
        <Plus class="mr-1.5 h-4 w-4" />
        {{ t("apiKeyPage.addApiKey") }}
      </Button>
    </template>

    <template #loading>
      <div class="flex flex-col items-center justify-center py-20">
        <Loader2 class="mb-2 h-5 w-5 animate-spin text-gray-400" />
        <span class="text-sm font-medium text-gray-500">
          {{ t("apiKeyPage.loading") }}
        </span>
      </div>
    </template>

    <template #error="{ error: pageError }">
      <div class="rounded-lg border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-600">
        {{ pageError }}
      </div>
    </template>

    <template #empty>
      <div class="flex flex-col items-center justify-center py-20">
        <KeyRound class="mb-4 h-10 w-10 stroke-1 text-gray-400" />
        <span class="text-sm font-medium text-gray-500">
          {{ t("apiKeyPage.noData") }}
        </span>
      </div>
    </template>

    <StatsStrip :items="summaryCards" grid-class="grid-cols-2 sm:grid-cols-3 xl:grid-cols-5" />

    <div>
      <ApiKeyTable
        :api-keys="apiKeys"
        :runtime-by-id="runtimeById"
        :selected-key-id="selectedKeyId"
        @select="onSelectKey"
      />
    </div>

    <ApiKeyDetailDrawer
      :open="isDetailOpen"
      :detail="selectedDetail"
      :runtime="selectedRuntimeView"
      :detail-loading="detailLoading"
      :secret-reveal="secretReveal"
      :provider-name-by-id="providerStore.providerNameById"
      :model-name-by-id="modelStore.modelNameById"
      :logical-models="logicalModels"
      @reveal="openSensitiveAction('reveal', $event)"
      @rotate="openSensitiveAction('rotate', $event)"
      @edit="handleStartEditing"
      @delete="openSensitiveAction('delete', $event)"
      @copy-secret="copySecret"
      @close-secret="secretState.setRevealedSecret(null)"
      @cost="openKeyCosts"
      @credit-changed="handleCreditChanged"
      @update:open="onDetailOpenChange"
    />

    <template #modals>
      <ApiKeyEditDialog
        v-model:is-open="showEditDialog"
        :initial-data="editingDetail"
        :providers="providerStore.providers"
        :models="modelStore.models"
        :logical-models="logicalModels"
        @save-success="handleSaveSuccess"
      />
      <ApiKeySensitiveActionDialog
        v-if="sensitiveAction"
        v-model:open="isSensitiveActionOpen"
        :action="sensitiveAction.action"
        :target-name="sensitiveAction.targetName"
        :loading="isSensitiveActionBusy"
        @confirm="confirmSensitiveAction"
      />
      <ApiKeySecretDialog
        :secret="secretState.issuedSecret.value"
        @copy="copySecret"
        @acknowledge="secretState.setIssuedSecret(null)"
      />
    </template>
  </CrudPageLayout>
</template>
