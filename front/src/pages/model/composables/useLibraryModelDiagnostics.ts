import { onBeforeUnmount, reactive, ref, shallowRef, watch, watchEffect } from "vue";
import { useI18n } from "vue-i18n";

import { planModelDiagnostics } from "@/services/modelDiagnostics";
import { getProviderDetail } from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type { ModelDiagnosticPlan, ModelSummaryItem, ProviderListItem } from "@/services/types";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import {
  diagnosticPlanItemId,
  useModelDiagnostics,
} from "@/pages/provider-edit/composables/useModelDiagnostics";
import { LatestDiagnosticTargetBindings } from "@/pages/provider-edit/composables/diagnosticTargetBindings";
import { mapProviderCredentialSummary } from "@/pages/provider-edit/composables/providerEditState";
import type {
  LocalEditableModelItem,
  LocalProviderCredentialItem,
  QuickDiagnosticDisplay,
} from "@/pages/provider-edit/types";

interface AdvancedSelection {
  providerId: number;
  model: LocalEditableModelItem;
  models: LocalEditableModelItem[];
  credentials: LocalProviderCredentialItem[];
  apis: ReturnType<typeof useChannelDefinitionStore>["definitions"][number]["apis"];
  disabledApis: ProviderListItem["provider"]["channel_config"]["config"]["generation_api_policy"]["disabled_apis"];
  credentialForm: ReturnType<typeof useChannelDefinitionStore>["definitions"][number]["credential_form"];
}

const toEditableModel = (model: ProviderListItem["models"][number]): LocalEditableModelItem => ({
  id: model.id,
  revision: model.revision,
  public_name: model.public_name,
  upstream_model_name: model.upstream_model_name,
  capabilities: [...model.capabilities],
  default_image_tool_model_id: model.default_image_tool_model_id,
  billing_profiles: [...model.billing_profiles],
  channel_operations: [...model.channel_operations],
  is_enabled: model.is_enabled,
  direct_access_enabled: model.direct_access_enabled,
  isEditing: false,
  checkStatus: "unchecked",
});

export function useLibraryModelDiagnostics() {
  const { t } = useI18n();
  const controller = useModelDiagnostics();
  const definitionStore = useChannelDefinitionStore();
  const bindings = new LatestDiagnosticTargetBindings();
  const states = reactive<Record<number, QuickDiagnosticDisplay | undefined>>({});
  const advancedOpen = ref(false);
  const advancedSelection = shallowRef<AdvancedSelection | null>(null);
  const quickDialogOpen = ref(false);
  const quickTarget = shallowRef<ModelSummaryItem | null>(null);
  const hostOptions = ref<Array<{ value: number; label: string }>>([]);
  const hostModelId = ref<number | null>(null);
  const quickPreview = shallowRef<ModelDiagnosticPlan | null>(null);
  const quickPreviewLoading = ref(false);
  const quickPreviewError = ref<string | null>(null);
  const preparingModels = new Set<number>();
  let previewController: AbortController | null = null;
  let previewGeneration = 0;
  let advancedGeneration = 0;
  let disposed = false;

  const selection = (model: ModelSummaryItem, hostId: number | null) => ({
    entry_kind: "MODEL_QUICK" as const,
    model_id: model.id,
    ...(hostId !== null ? { host_model_id: hostId } : {}),
  });

  const runQuick = async (
    model: ModelSummaryItem,
    hostId: number | null = null,
    preview?: ModelDiagnosticPlan,
  ) => {
    if (disposed || states[model.id]?.status === "queued" || states[model.id]?.status === "checking") return;
    const groupId = `library-model:${model.id}`;
    bindings.supersede("model", model.id);
    states[model.id] = { status: "queued" };
    try {
      const { prepared, summary } = await controller.prepareAndStart(
        groupId,
        model.provider_id,
        selection(model, hostId),
        {
          preview,
          onPrepared: (plan) => {
            for (const item of plan.items) {
              if (!item.executable) {
                states[model.id] = { status: "skipped", message: item.exclusion_reason };
                continue;
              }
              bindings.bind(`${groupId}:${diagnosticPlanItemId(item)}`, {
                kind: "model",
                id: model.id,
                api: item.api.api_id,
                credential: "",
                caseId: item.case_id,
              });
            }
          },
        },
      );
      if (!prepared.items.some((item) => item.executable)) {
        states[model.id] = { status: "skipped", message: t("providerEditPage.diagnostics.notApplicable") };
      }
      if (summary.items.length) {
        const failed = summary.items.filter((item) => item.status !== "SUCCEEDED").length;
        toastController[failed ? "warn" : "success"](t("providerEditPage.diagnostics.batchSummary", {
          success: summary.items.length - failed,
          failed,
        }));
      }
    } catch (error) {
      if (disposed) return;
      if (error instanceof DOMException && error.name === "AbortError") {
        if (states[model.id]?.status === "queued") states[model.id] = undefined;
        return;
      }
      const message = error instanceof Error ? error.message : t("common.unknownError");
      states[model.id] = { status: "error", message };
      toastController.error(t("providerEditPage.diagnostics.startFailed"), message);
    }
  };

  const startQuick = async (model: ModelSummaryItem) => {
    if (disposed || preparingModels.has(model.id) || states[model.id]?.status === "queued" || states[model.id]?.status === "checking") return;
    if (!model.capabilities.includes("HOSTED_IMAGE_TOOL")) {
      void runQuick(model);
      return;
    }
    preparingModels.add(model.id);
    states[model.id] = { status: "queued" };
    try {
      const detail = await getProviderDetail(model.provider_id);
      if (disposed) return;
      const candidates = detail.models.filter((item) => item.is_enabled
        && item.capabilities.includes("CONVERSATION")
        && item.capabilities.includes("CONVERSATION_IMAGE_OUTPUT"));
      if (candidates.length === 1) {
        states[model.id] = undefined;
        void runQuick(model, candidates[0].id);
      } else if (candidates.length > 1) {
        states[model.id] = undefined;
        quickTarget.value = model;
        hostOptions.value = candidates.map((item) => ({ value: item.id, label: item.public_name }));
        hostModelId.value = null;
        quickPreview.value = null;
        quickPreviewError.value = null;
        quickDialogOpen.value = true;
      } else {
        states[model.id] = { status: "skipped", message: t("providerEditPage.diagnostics.notApplicable") };
      }
    } catch (error) {
      if (disposed) return;
      const message = error instanceof Error ? error.message : t("common.unknownError");
      states[model.id] = { status: "error", message };
      toastController.error(t("providerEditPage.diagnostics.startFailed"), message);
    } finally {
      preparingModels.delete(model.id);
    }
  };

  const refreshQuickPreview = async () => {
    previewController?.abort();
    const generation = ++previewGeneration;
    const model = quickTarget.value;
    if (disposed || !quickDialogOpen.value || !model || hostModelId.value === null) {
      quickPreview.value = null;
      quickPreviewLoading.value = false;
      return;
    }
    const controller = new AbortController();
    previewController = controller;
    quickPreviewLoading.value = true;
    quickPreviewError.value = null;
    try {
      const plan = await planModelDiagnostics(model.provider_id, {
        ...selection(model, hostModelId.value),
        intent: "PREVIEW",
      }, controller.signal);
      if (generation === previewGeneration) quickPreview.value = plan;
    } catch (error) {
      if (!controller.signal.aborted && generation === previewGeneration) {
        quickPreview.value = null;
        quickPreviewError.value = error instanceof Error ? error.message : t("common.unknownError");
      }
    } finally {
      if (generation === previewGeneration) quickPreviewLoading.value = false;
    }
  };
  watch([quickDialogOpen, hostModelId], () => { void refreshQuickPreview(); });

  const confirmQuick = () => {
    const model = quickTarget.value;
    if (!model || hostModelId.value === null || !quickPreview.value) return;
    quickDialogOpen.value = false;
    void runQuick(model, hostModelId.value, quickPreview.value);
  };

  const openAdvanced = async (model: ModelSummaryItem) => {
    if (disposed) return;
    const generation = ++advancedGeneration;
    try {
      const [detail, definitions] = await Promise.all([
        getProviderDetail(model.provider_id),
        definitionStore.fetchDefinitions(),
      ]);
      if (disposed || generation !== advancedGeneration) return;
      const definition = definitions.find((item) => item.channel_type === detail.provider.channel_type);
      if (!definition) throw new Error(t("providerEditPage.alert.channelDefinitionsFailed"));
      const models = detail.models.map(toEditableModel);
      const target = models.find((item) => item.id === model.id);
      if (!target) throw new Error(t("providerEditPage.diagnostics.notApplicable"));
      advancedSelection.value = {
        providerId: detail.provider.id,
        model: target,
        models,
        credentials: detail.provider_credentials.map(mapProviderCredentialSummary)
          .filter((item): item is LocalProviderCredentialItem => item !== null),
        apis: definition.apis,
        disabledApis: detail.provider.channel_config.config.generation_api_policy.disabled_apis,
        credentialForm: definition.credential_form,
      };
      advancedOpen.value = true;
    } catch (error) {
      if (disposed || generation !== advancedGeneration) return;
      const message = error instanceof Error ? error.message : t("common.unknownError");
      toastController.error(t("providerEditPage.diagnostics.startFailed"), message);
    }
  };

  watchEffect(() => {
    for (const [key, state] of controller.itemStates) {
      const binding = bindings.current(key);
      if (!binding) continue;
      states[binding.id] = {
        status: state.status === "PENDING" ? "queued"
          : state.status === "RUNNING" ? "checking"
            : state.status === "SUCCEEDED" ? "success" : "error",
        api: binding.api,
        credential: binding.credential,
        caseId: binding.caseId,
        elapsedMs: state.result?.elapsed_ms,
        message: state.error ?? state.result?.error,
        result: state.result ?? undefined,
      };
    }
  });

  onBeforeUnmount(() => {
    disposed = true;
    previewGeneration += 1;
    advancedGeneration += 1;
    previewController?.abort();
  });
  return {
    controller,
    states,
    startQuick,
    quickDialogOpen,
    quickTarget,
    hostOptions,
    hostModelId,
    quickPreview,
    quickPreviewLoading,
    quickPreviewError,
    confirmQuick,
    advancedOpen,
    advancedSelection,
    openAdvanced,
  };
}
