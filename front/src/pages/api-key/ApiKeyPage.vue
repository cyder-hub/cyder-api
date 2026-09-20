<script setup lang="ts">
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { KeyRound, Loader2, Plus } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import ApiKeyDetailDrawer from "./components/ApiKeyDetailDrawer.vue";
import ApiKeyEditDialog from "./components/ApiKeyEditDialog.vue";
import ApiKeySecretDialog from "./components/ApiKeySecretDialog.vue";
import ApiKeySetSecretDialog from "./components/ApiKeySetSecretDialog.vue";
import ApiKeySensitiveActionDialog, {
  type ApiKeySensitiveAction,
} from "./components/ApiKeySensitiveActionDialog.vue";
import ApiKeyTable from "./components/ApiKeyTable.vue";
import { useApiKeyDetail } from "./composables/useApiKeyDetail";
import { useApiKeyGovernance } from "./composables/useApiKeyGovernance";
import { useApiKeyList } from "./composables/useApiKeyList";
import { useApiKeySecretState } from "./composables/useApiKeySecretState";
import { useAuthStore } from "@/store/authStore";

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
  todayCostById,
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
  handleSetKeySecret,
  handleDeleteKey,
} = apiKeyGovernance;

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
const setSecretTarget = ref<{ id: number; targetName: string } | null>(null);
const isSetSecretBusy = ref(false);
const isSensitiveActionOpen = computed({
  get: () => sensitiveAction.value !== null,
  set: (open: boolean) => {
    if (!open && !isSensitiveActionBusy.value) {
      sensitiveAction.value = null;
    }
  },
});
const isSetSecretOpen = computed({
  get: () => setSecretTarget.value !== null,
  set: (open: boolean) => {
    if (!open && !isSetSecretBusy.value) setSecretTarget.value = null;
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

function openSensitiveAction(action: ApiKeySensitiveAction, id: number) {
  const target = apiKeys.value.find((item) => item.id === id);
  sensitiveAction.value = {
    action,
    id,
    targetName: target?.name ?? String(id),
  };
}

function openSetSecret(id: number) {
  const target = apiKeys.value.find((item) => item.id === id);
  setSecretTarget.value = {
    id,
    targetName: target?.name ?? String(id),
  };
}

async function confirmSetSecret(apiKey: string) {
  const pending = setSecretTarget.value;
  if (!pending || isSetSecretBusy.value) return;
  isSetSecretBusy.value = true;
  try {
    if (await handleSetKeySecret(pending.id, apiKey)) {
      setSecretTarget.value = null;
    }
  } finally {
    isSetSecretBusy.value = false;
  }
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
  setSecretTarget.value = null;
  secretState.leaveRoute();
});

watch(
  () => authStore.lifecycle,
  (lifecycle) => {
    if (lifecycle === "anonymous") {
      sensitiveAction.value = null;
      setSecretTarget.value = null;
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
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill flex flex-col gap-4 sm:gap-5"
  >
    <template #actions>
      <Button
        variant="outline"
        class="w-full sm:w-auto"
        @click="handleStartEditing()"
      >
        <Plus />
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

    <ApiKeyTable
      v-if="!loading && !error && apiKeys.length"
      :api-keys="apiKeys"
      :runtime-by-id="runtimeById"
      :today-cost-by-id="todayCostById"
      :selected-key-id="selectedKeyId"
      @select="onSelectKey"
    />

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
      @set-secret="openSetSecret"
      @edit="handleStartEditing"
      @delete="openSensitiveAction('delete', $event)"
      @copy-secret="copySecret"
      @close-secret="secretState.setRevealedSecret(null)"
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
      <ApiKeySetSecretDialog
        v-if="setSecretTarget"
        v-model:open="isSetSecretOpen"
        :target-name="setSecretTarget.targetName"
        :loading="isSetSecretBusy"
        @confirm="confirmSetSecret"
      />
      <ApiKeySecretDialog
        :secret="secretState.issuedSecret.value"
        @copy="copySecret"
        @acknowledge="secretState.setIssuedSecret(null)"
      />
    </template>
  </CrudPageLayout>
</template>
