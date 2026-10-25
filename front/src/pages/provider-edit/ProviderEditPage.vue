<template>
  <div class="app-page">
    <div class="app-page-shell">
      <PageHeader :title="pageTitle">
        <template #actions>
          <Button variant="outline" @click="router.push({ name: RouteName.Provider })">
            <ArrowLeft class="h-4 w-4 mr-1.5" />
            {{ $t("providerEditPage.buttonBackToList") }}
          </Button>
        </template>
      </PageHeader>

      <div v-if="isLoading" class="flex items-center justify-center py-16">
        <Loader2 class="h-5 w-5 animate-spin text-gray-400 mr-2" />
        <span class="text-sm font-medium text-gray-500">{{
          $t("providerEditPage.loadingData")
        }}</span>
      </div>

      <div
        v-else-if="errorMsg"
        class="flex flex-col items-center justify-center py-20"
      >
        <AlertCircle class="h-10 w-10 stroke-1 text-red-500 mb-2" />
        <span class="text-sm font-medium text-red-500">{{ errorMsg }}</span>
      </div>

      <template v-else-if="editingData">
        <div class="space-y-5 sm:space-y-6">
          <Tabs v-model="activeTab">
            <TabsList class="w-full justify-start overflow-x-auto">
              <TabsTrigger v-for="tab in providerEditTabs" :key="tab.id" :value="tab.id">
                {{ $t(tab.labelKey) }}
              </TabsTrigger>
            </TabsList>
          </Tabs>

          <template v-if="activeTab === 'base'">
            <ProviderBaseInfoForm
              v-model:editingData="editingData"
              @draft-channel-change="draftChannel = $event"
            />
          </template>

          <template v-else-if="activeTab === 'models'">
            <ProviderModelList
              v-model:editingData="editingData"
              :diagnostic-states="modelDiagnosticStates"
              :diagnostics-busy="quickDialogLoading || modelDiagnosticsBusy"
              @check-single="openModelQuick"
              @check-all="openAllModels"
              @advanced="openAdvanced"
            />
          </template>

          <template v-else-if="activeTab === 'credentials'">
            <ProviderCredentialList
              v-model:editingData="editingData"
              :diagnostic-states="credentialDiagnosticStates"
              :diagnostics-busy="quickDialogLoading || credentialDiagnosticsBusy"
              @check-single="openCredentialQuick"
              @check-all="openAllCredentials"
            />
          </template>

          <template v-else-if="activeTab === 'patch' && editingData.id">
            <ProviderRequestPatchPanel
              :provider-id="editingData.id"
              :channel-type="editingData.channel_type"
            />
          </template>

        </div>

        <ProviderQuickDiagnosticDialog
          v-model:open="quickDialogOpen"
          :label="quickDialogLabel"
          :needs-reference-model="quickNeedsReferenceModel"
          :needs-host-model="quickNeedsHostModel"
          :reference-models="referenceModelOptions"
          :host-models="hostModelOptions"
          :reference-model-id="referenceModelId"
          :host-model-id="hostModelId"
          :preview="quickPreview"
          :loading="quickDialogLoading"
          :error="quickDialogError"
          @update:reference-model-id="referenceModelId = $event"
          @update:host-model-id="hostModelId = $event"
          @confirm="startQuickDiagnostic"
        />
        <ProviderDiagnosticDialog
          v-if="advancedModel && editingData.id && channelDefinition"
          v-model:open="advancedOpen"
          :provider-id="editingData.id"
          :model="advancedModel"
          :apis="channelDefinition.apis"
          :disabled-apis="editingData.channel_config.config.generation_api_policy.disabled_apis"
          :credential-form="channelDefinition.credential_form"
          :credentials="editingData.provider_credentials"
          :models="editingData.models"
          :controller="diagnostics"
        />

      </template>
    </div>
  </div>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, reactive, ref, watch, watchEffect } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { onBeforeRouteLeave } from "vue-router";
import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  ArrowLeft,
  Loader2,
  AlertCircle,
} from "lucide-vue-next";

import { useProviderEdit } from "./composables/useProviderEdit";
import type { ProviderDraftChannel } from "./composables/useProviderCheck";
import { diagnosticPlanItemId, useModelDiagnostics } from "./composables/useModelDiagnostics";
import {
  LatestDiagnosticTargetBindings,
  diagnosticPlanTargetId,
} from "./composables/diagnosticTargetBindings";
import { planModelDiagnostics } from "@/services/modelDiagnostics";
import type { ModelDiagnosticPlan, ModelDiagnosticPlanRequest } from "@/services/types";
import { confirm, toastController } from "@/services/uiFeedback";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import type { QuickDiagnosticDisplay } from "./types";
import { quickDiagnosticNeedsDialog, type QuickDiagnosticEntryKind } from "./composables/diagnosticViewModel";
import ProviderBaseInfoForm from "./components/ProviderBaseInfoForm.vue";
import ProviderModelList from "./components/ProviderModelList.vue";
import ProviderCredentialList from "./components/ProviderCredentialList.vue";
import ProviderQuickDiagnosticDialog from "./components/ProviderQuickDiagnosticDialog.vue";
import ProviderDiagnosticDialog from "./components/ProviderDiagnosticDialog.vue";
import ProviderRequestPatchPanel from "./components/ProviderRequestPatchPanel.vue";

const { t: $t } = useI18n();
const router = useRouter();
const route = useRoute();
const {
  isLoading,
  errorMsg,
  editingData,
  pageTitle,
} = useProviderEdit();

type ProviderEditTab = "base" | "models" | "credentials" | "patch";
const routeTab = route.query.tab;
const activeTab = ref<ProviderEditTab>(
  routeTab === "models" ||
    routeTab === "credentials" ||
    routeTab === "patch"
    ? routeTab
    : "base",
);
const providerEditTabs = computed(() => [
  { id: "base" as const, labelKey: "providerEditPage.tabs.base" },
  { id: "models" as const, labelKey: "providerEditPage.tabs.models" },
  { id: "credentials" as const, labelKey: "providerEditPage.tabs.credentials" },
  ...(editingData.value?.id
    ? [{ id: "patch" as const, labelKey: "providerEditPage.tabs.patch" }]
    : []),
]);

watch(
  () => route.query.tab,
  (tab) => {
    if (
      tab === "models" ||
      tab === "credentials" ||
      tab === "patch" ||
      tab === "base"
    ) {
      activeTab.value = tab;
    }
  },
);

const draftChannel = ref<ProviderDraftChannel | null>(null);

const diagnostics = useModelDiagnostics();
const beforeUnload = (event: BeforeUnloadEvent) => {
  if (!diagnostics.isRunning.value) return;
  event.preventDefault();
  event.returnValue = "";
};
window.addEventListener("beforeunload", beforeUnload);
onBeforeUnmount(() => {
  previewGeneration += 1;
  previewController?.abort();
  window.removeEventListener("beforeunload", beforeUnload);
});
const channelDefinitionStore = useChannelDefinitionStore();
const channelDefinition = computed(() => editingData.value
  ? channelDefinitionStore.byType.get(editingData.value.channel_type) ?? null
  : null);
const advancedOpen = ref(false);
const advancedModelId = ref<number | null>(null);
const advancedModel = computed(() => editingData.value?.models.find((model) => model.id === advancedModelId.value) ?? null);
const openAdvanced = (modelId: number) => {
  advancedModelId.value = modelId;
  advancedOpen.value = true;
};
onBeforeRouteLeave(async () => {
  if (!diagnostics.isRunning.value) return true;
  const leave = await confirm({
    title: $t("providerEditPage.diagnostics.closeConfirmTitle"),
    description: $t("providerEditPage.diagnostics.closeConfirmDescription"),
  });
  if (leave) diagnostics.cancelAll();
  return leave;
});
const modelDiagnosticStates = reactive<Record<number, QuickDiagnosticDisplay | undefined>>({});
const credentialDiagnosticStates = reactive<Record<number, QuickDiagnosticDisplay | undefined>>({});
const bindings = new LatestDiagnosticTargetBindings();
const quickDialogOpen = ref(false);
const quickDialogLoading = ref(false);
const quickDialogError = ref<string | null>(null);
const quickPreview = ref<ModelDiagnosticPlan | null>(null);
const quickEntryKind = ref<QuickDiagnosticEntryKind>("ALL_MODELS");
const quickTargetId = ref<number | null>(null);
const referenceModelId = ref<number | null>(null);
const hostModelId = ref<number | null>(null);
let previewController: AbortController | null = null;
let previewGeneration = 0;

const quickNeedsReferenceModel = computed(() =>
  quickEntryKind.value === "CREDENTIAL_QUICK" || quickEntryKind.value === "ALL_CREDENTIALS",
);
const quickDialogLabel = computed(() => {
  if (quickEntryKind.value === "MODEL_QUICK") {
    return editingData.value?.models.find((model) => model.id === quickTargetId.value)?.public_name ?? "";
  }
  if (quickEntryKind.value === "CREDENTIAL_QUICK") {
    const key = editingData.value?.provider_credentials.find((item) => item.id === quickTargetId.value);
    return key ? key.key_mask : "";
  }
  return $t(quickEntryKind.value === "ALL_MODELS"
    ? "providerEditPage.diagnostics.checkAllModels"
    : "providerEditPage.diagnostics.checkAllCredentials");
});
const quickCapableModels = computed(() => (editingData.value?.models ?? []).filter((model) =>
  model.id !== null && model.capabilities.some((capability) => [
    "CONVERSATION", "EMBEDDING", "RERANK", "COUNT_TOKENS", "IMAGE_GENERATION", "IMAGE_EDIT", "HOSTED_IMAGE_TOOL",
  ].includes(capability)),
));
const referenceModelOptions = computed(() => quickCapableModels.value
  .filter((model) => model.is_enabled)
  .map((model) => ({ value: model.id as number, label: model.public_name })));
const hostModelOptions = computed(() => (editingData.value?.models ?? [])
  .filter((model) => model.id !== null && model.is_enabled
    && model.capabilities.includes("CONVERSATION")
    && model.capabilities.includes("CONVERSATION_IMAGE_OUTPUT"))
  .map((model) => ({ value: model.id as number, label: model.public_name })));
const modelUsesHostedImageTool = (modelId: number | null) => (editingData.value?.models ?? [])
  .some((model) => model.id === modelId && model.is_enabled && model.capabilities.includes("HOSTED_IMAGE_TOOL"));
const quickNeedsHostModel = computed(() => {
  if (quickEntryKind.value === "MODEL_QUICK") return modelUsesHostedImageTool(quickTargetId.value);
  if (quickEntryKind.value === "ALL_MODELS") return (editingData.value?.models ?? [])
    .some((model) => model.id !== null && model.is_enabled && model.capabilities.includes("HOSTED_IMAGE_TOOL"));
  return modelUsesHostedImageTool(referenceModelId.value);
});
const modelDiagnosticsBusy = computed(() => Object.values(modelDiagnosticStates)
  .some((state) => state?.status === "queued" || state?.status === "checking"));
const credentialDiagnosticsBusy = computed(() => Object.values(credentialDiagnosticStates)
  .some((state) => state?.status === "queued" || state?.status === "checking"));

const quickSelection = (): Omit<ModelDiagnosticPlanRequest, "intent" | "preview_fingerprint"> => ({
  entry_kind: quickEntryKind.value,
  ...(quickEntryKind.value === "MODEL_QUICK" ? { model_id: quickTargetId.value ?? undefined } : {}),
  ...(quickEntryKind.value === "CREDENTIAL_QUICK" ? { provider_credential_id: quickTargetId.value ?? undefined } : {}),
  ...(quickNeedsReferenceModel.value ? { reference_model_id: referenceModelId.value ?? undefined } : {}),
  ...(quickNeedsHostModel.value && hostModelId.value !== null ? { host_model_id: hostModelId.value } : {}),
});

const refreshQuickPreview = async () => {
  previewController?.abort();
  const generation = ++previewGeneration;
  const providerId = editingData.value?.id;
  if (!quickDialogOpen.value || !providerId
    || (quickNeedsReferenceModel.value && referenceModelId.value === null)
    || (quickNeedsHostModel.value && hostModelId.value === null)) {
    quickPreview.value = null;
    return;
  }
  const controller = new AbortController();
  previewController = controller;
  quickDialogLoading.value = true;
  quickDialogError.value = null;
  try {
    const result = await planModelDiagnostics(providerId, { ...quickSelection(), intent: "PREVIEW" }, controller.signal);
    if (generation === previewGeneration) quickPreview.value = result;
  } catch (error) {
    if (!controller.signal.aborted && generation === previewGeneration) {
      quickPreview.value = null;
      quickDialogError.value = error instanceof Error ? error.message : $t("common.unknownError");
    }
  } finally {
    if (generation === previewGeneration) quickDialogLoading.value = false;
  }
};

watch([quickDialogOpen, referenceModelId, hostModelId, quickNeedsHostModel], () => { void refreshQuickPreview(); });

watch([quickNeedsHostModel, hostModelOptions], ([needsHost, candidates]) => {
  if (!needsHost) return;
  if (hostModelId.value !== null && !candidates.some((option) => option.value === hostModelId.value)) hostModelId.value = null;
  if (candidates.length === 1) hostModelId.value = candidates[0].value;
}, { deep: true });

const openQuickDialog = (kind: QuickDiagnosticEntryKind, targetId: number | null = null) => {
  if (!editingData.value?.id) {
    toastController.warn($t("providerEditPage.alert.providerNotSavedForCheck"));
    return;
  }
  quickEntryKind.value = kind;
  quickTargetId.value = targetId;
  quickPreview.value = null;
  quickDialogError.value = null;
  if (kind === "CREDENTIAL_QUICK" || kind === "ALL_CREDENTIALS") {
    const candidates = referenceModelOptions.value;
    if (referenceModelId.value !== null && !candidates.some((option) => option.value === referenceModelId.value)) referenceModelId.value = null;
    if (candidates.length === 1) referenceModelId.value = candidates[0].value;
  }
  if (quickNeedsHostModel.value) {
    const candidates = hostModelOptions.value;
    if (hostModelId.value !== null && !candidates.some((option) => option.value === hostModelId.value)) hostModelId.value = null;
    if (candidates.length === 1) hostModelId.value = candidates[0].value;
  }
  if (quickDiagnosticNeedsDialog(
    kind,
    quickNeedsReferenceModel.value,
    referenceModelOptions.value.length,
    quickNeedsHostModel.value,
    hostModelOptions.value.length,
  )) {
    quickDialogOpen.value = true;
  } else {
    void startQuickDiagnostic(true);
  }
};
const openModelQuick = (id: number) => openQuickDialog("MODEL_QUICK", id);
const openCredentialQuick = (id: number) => openQuickDialog("CREDENTIAL_QUICK", id);
const openAllModels = () => openQuickDialog("ALL_MODELS");
const openAllCredentials = () => openQuickDialog("ALL_CREDENTIALS");

const setInitialTargetStates = (kind: QuickDiagnosticEntryKind) => {
  const data = editingData.value;
  if (!data) return;
  if (kind === "MODEL_QUICK" && quickTargetId.value !== null) {
    bindings.supersede("model", quickTargetId.value);
    modelDiagnosticStates[quickTargetId.value] = { status: "queued" };
  }
  if (kind === "CREDENTIAL_QUICK" && quickTargetId.value !== null) {
    bindings.supersede("credential", quickTargetId.value);
    credentialDiagnosticStates[quickTargetId.value] = { status: "queued" };
  }
  if (kind === "ALL_MODELS") for (const model of data.models) if (model.id !== null) {
    bindings.supersede("model", model.id);
    modelDiagnosticStates[model.id] = model.is_enabled
      ? { status: "queued" }
      : { status: "skipped", message: $t("providerEditPage.diagnostics.disabledBatchSkip") };
  }
  if (kind === "ALL_CREDENTIALS") for (const credential of data.provider_credentials) {
    bindings.supersede("credential", credential.id);
    credentialDiagnosticStates[credential.id] = credential.is_enabled
      ? { status: "queued" }
      : { status: "skipped", message: $t("providerEditPage.diagnostics.disabledBatchSkip") };
  }
};

const startQuickDiagnostic = async (withoutConfirmation = false) => {
  const providerId = editingData.value?.id;
  const preview = quickPreview.value ?? undefined;
  if (!providerId || (!preview && !withoutConfirmation) || preview?.max_requests === 0) return;
  const kind = quickEntryKind.value;
  const target = quickTargetId.value;
  const selection = quickSelection();
  const groupId = `${kind}:${target ?? "all"}`;
  quickDialogOpen.value = false;
  setInitialTargetStates(kind);
  try {
    const { summary } = await diagnostics.prepareAndStart(groupId, providerId, selection, { preview, onPrepared: (prepared) => {
      const plannedIds = new Set<number>();
      for (const item of prepared.items) {
        const id = diagnosticPlanTargetId(item, kind);
        if (id === null) continue;
        plannedIds.add(id);
        if (!item.executable) {
          const skipped = { status: "skipped", message: item.exclusion_reason } as const;
          if (kind === "CREDENTIAL_QUICK" || kind === "ALL_CREDENTIALS") credentialDiagnosticStates[id] = skipped;
          else modelDiagnosticStates[id] = skipped;
          continue;
        }
        const credential = editingData.value?.provider_credentials.find((entry) => entry.id === item.provider_credential_id);
        bindings.bind(`${groupId}:${diagnosticPlanItemId(item)}`, {
          kind: kind === "CREDENTIAL_QUICK" || kind === "ALL_CREDENTIALS" ? "credential" : "model",
          id,
          api: item.api.api_id,
          credential: credential ? credential.key_mask : String(item.provider_credential_id ?? ""),
          caseId: item.case_id,
        });
      }
      if (kind === "ALL_MODELS") for (const model of editingData.value?.models ?? []) {
        if (model.id !== null && modelDiagnosticStates[model.id]?.status === "queued" && !plannedIds.has(model.id)) {
          modelDiagnosticStates[model.id] = { status: "skipped", message: $t("providerEditPage.diagnostics.notApplicable") };
        }
      }
      if (kind === "MODEL_QUICK" && target !== null && !plannedIds.has(target)) {
        modelDiagnosticStates[target] = { status: "skipped", message: $t("providerEditPage.diagnostics.notApplicable") };
      }
      if (kind === "CREDENTIAL_QUICK" && target !== null && !plannedIds.has(target)) {
        credentialDiagnosticStates[target] = { status: "skipped", message: $t("providerEditPage.diagnostics.notApplicable") };
      }
      if (kind === "ALL_CREDENTIALS") for (const credential of editingData.value?.provider_credentials ?? []) {
        if (credentialDiagnosticStates[credential.id]?.status === "queued" && !plannedIds.has(credential.id)) {
          credentialDiagnosticStates[credential.id] = { status: "skipped", message: $t("providerEditPage.diagnostics.notApplicable") };
        }
      }
    } });
    const failed = summary.items.filter((item) => item.status !== "SUCCEEDED").length;
    toastController[failed ? "warn" : "success"]($t("providerEditPage.diagnostics.batchSummary", {
      success: summary.items.length - failed,
      failed,
    }));
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") return;
    const message = error instanceof Error ? error.message : $t("common.unknownError");
    if (kind === "MODEL_QUICK" && target !== null) modelDiagnosticStates[target] = { status: "error", message };
    if (kind === "CREDENTIAL_QUICK" && target !== null) credentialDiagnosticStates[target] = { status: "error", message };
    if (kind === "ALL_MODELS") for (const model of editingData.value?.models ?? []) {
      if (model.id !== null && modelDiagnosticStates[model.id]?.status === "queued") modelDiagnosticStates[model.id] = { status: "error", message };
    }
    if (kind === "ALL_CREDENTIALS") for (const credential of editingData.value?.provider_credentials ?? []) {
      if (credentialDiagnosticStates[credential.id]?.status === "queued") credentialDiagnosticStates[credential.id] = { status: "error", message };
    }
    toastController.error($t("providerEditPage.diagnostics.startFailed"), message);
  }
};

watch(
  [editingData, () => route.query.diagnostic, () => route.query.model_id],
  ([data, action, rawModelId]) => {
    if (!data?.id || (action !== "quick" && action !== "advanced") || typeof rawModelId !== "string") return;
    const modelId = Number(rawModelId);
    if (!Number.isSafeInteger(modelId) || !data.models.some((model) => model.id === modelId)) return;
    const query = { ...route.query };
    delete query.diagnostic;
    delete query.model_id;
    void router.replace({ query });
    if (action === "quick") openModelQuick(modelId);
    else openAdvanced(modelId);
  },
  { immediate: true },
);

watchEffect(() => {
  for (const [key, state] of diagnostics.itemStates) {
    const binding = bindings.current(key);
    if (!binding) continue;
    const status = state.status === "PENDING" ? "queued"
      : state.status === "RUNNING" ? "checking"
        : state.status === "SUCCEEDED" ? "success" : "error";
    const display: QuickDiagnosticDisplay = {
      status,
      api: binding.api,
      credential: binding.credential,
      caseId: binding.caseId,
      elapsedMs: state.result?.elapsed_ms,
      message: state.error ?? state.result?.error,
      result: state.result ?? undefined,
    };
    if (binding.kind === "model") modelDiagnosticStates[binding.id] = display;
    else credentialDiagnosticStates[binding.id] = display;
  }
});
</script>
