import { computed, onBeforeUnmount, reactive, ref, watch, watchEffect, type Ref } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, onBeforeRouteUpdate, useRoute, useRouter } from "vue-router";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import { planModelDiagnostics } from "@/services/modelDiagnostics";
import { confirm, toastController } from "@/services/uiFeedback";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import type { ModelDiagnosticPlan, ModelDiagnosticPlanRequest } from "@/services/types";
import type { QuickDiagnosticDisplay } from "../types";
import type { ProviderDiagnosticTargets } from "./providerDiagnosticTargets";
import { diagnosticPlanItemId, useModelDiagnostics } from "./useModelDiagnostics";
import { LatestDiagnosticTargetBindings, diagnosticPlanTargetId } from "./diagnosticTargetBindings";
import { quickDiagnosticNeedsDialog, type QuickDiagnosticEntryKind } from "./diagnosticViewModel";

export function useProviderDiagnostics(provider: Readonly<Ref<ProviderDiagnosticTargets | null>>, options: { onSettled?: (providerId: number) => void } = {}) {
  const { t: $t } = useI18n();
  const route = useRoute(), router = useRouter();
  let disposed = false;
  let ownerGeneration = 0;
  const diagnostics = useModelDiagnostics();
  const beforeUnload = (event: BeforeUnloadEvent) => {
    if (!diagnostics.isRunning.value) return;
    event.preventDefault();
    event.returnValue = "";
  };
  window.addEventListener("beforeunload", beforeUnload);

  const channelDefinitionStore = useChannelDefinitionStore();
  const channelDefinition = computed(() => provider.value
    ? channelDefinitionStore.byType.get(provider.value.channel_type) ?? null
    : null);
  const advancedOpen = ref(false);
  const advancedModelId = ref<number | null>(null);
  const advancedModel = computed(() => provider.value?.models.find((model) => model.id === advancedModelId.value) ?? null);
  const openAdvanced = (modelId: number) => {
    advancedModelId.value = modelId;
    advancedOpen.value = true;
  };
  const confirmLeave = async () => {
    if (!diagnostics.isRunning.value) return true;
    const leave = await confirm({
      title: $t("providerEditPage.diagnostics.closeConfirmTitle"),
      description: $t("providerEditPage.diagnostics.closeConfirmDescription"),
    });
    if (leave) diagnostics.cancelAll();
    return leave;
  };
  onBeforeRouteLeave(confirmLeave);
  onBeforeRouteUpdate((to, from) => to.params.id === from.params.id ? true : confirmLeave());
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
      return provider.value?.models.find((model) => model.id === quickTargetId.value)?.public_name ?? "";
    }
    if (quickEntryKind.value === "CREDENTIAL_QUICK") {
      const key = provider.value?.provider_credentials.find((item) => item.id === quickTargetId.value);
      return key ? key.key_mask : "";
    }
    return $t(quickEntryKind.value === "ALL_MODELS"
      ? "providerEditPage.diagnostics.checkAllModels"
      : "providerEditPage.diagnostics.checkAllCredentials");
  });
  const quickCapableModels = computed(() => (provider.value?.models ?? []).filter((model) =>
    model.id !== null && model.capabilities.some((capability) => [
      "CONVERSATION", "EMBEDDING", "RERANK", "COUNT_TOKENS", "IMAGE_GENERATION", "IMAGE_EDIT", "HOSTED_IMAGE_TOOL",
    ].includes(capability)),
  ));
  const referenceModelOptions = computed(() => quickCapableModels.value
    .filter((model) => model.is_enabled)
    .map((model) => ({ value: model.id as number, label: model.public_name })));
  const hostModelOptions = computed(() => (provider.value?.models ?? [])
    .filter((model) => model.id !== null && model.is_enabled
      && model.capabilities.includes("CONVERSATION")
      && model.capabilities.includes("CONVERSATION_IMAGE_OUTPUT"))
    .map((model) => ({ value: model.id as number, label: model.public_name })));
  const modelUsesHostedImageTool = (modelId: number | null) => (provider.value?.models ?? [])
    .some((model) => model.id === modelId && model.is_enabled && model.capabilities.includes("HOSTED_IMAGE_TOOL"));
  const quickNeedsHostModel = computed(() => {
    if (quickEntryKind.value === "MODEL_QUICK") return modelUsesHostedImageTool(quickTargetId.value);
    if (quickEntryKind.value === "ALL_MODELS") return (provider.value?.models ?? [])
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
    if (disposed) return;
    previewController?.abort();
    const generation = ++previewGeneration;
    const providerId = provider.value?.id;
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
    if (!provider.value?.id) {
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
    const data = provider.value;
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
    const scope = ownerGeneration, account = currentAccountGeneration();
    const providerId = provider.value?.id;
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
        if (disposed || scope !== ownerGeneration || account !== currentAccountGeneration() || provider.value?.id !== providerId) throw new DOMException("Superseded", "AbortError");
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
          const credential = provider.value?.provider_credentials.find((entry) => entry.id === item.provider_credential_id);
          bindings.bind(`${groupId}:${diagnosticPlanItemId(item)}`, {
            kind: kind === "CREDENTIAL_QUICK" || kind === "ALL_CREDENTIALS" ? "credential" : "model",
            id,
            api: item.api.api_id,
            credential: credential ? credential.key_mask : String(item.provider_credential_id ?? ""),
            caseId: item.case_id,
          });
        }
        if (kind === "ALL_MODELS") for (const model of provider.value?.models ?? []) {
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
        if (kind === "ALL_CREDENTIALS") for (const credential of provider.value?.provider_credentials ?? []) {
          if (credentialDiagnosticStates[credential.id]?.status === "queued" && !plannedIds.has(credential.id)) {
            credentialDiagnosticStates[credential.id] = { status: "skipped", message: $t("providerEditPage.diagnostics.notApplicable") };
          }
        }
      } });
      if (disposed || scope !== ownerGeneration || account !== currentAccountGeneration()) return;
      const failed = summary.items.filter((item) => item.status !== "SUCCEEDED").length;
      toastController[failed ? "warn" : "success"]($t("providerEditPage.diagnostics.batchSummary", {
        success: summary.items.length - failed,
        failed,
      }));
    } catch (error) {
      if (disposed || scope !== ownerGeneration || account !== currentAccountGeneration()) return;
      const cancelled = error instanceof DOMException && error.name === "AbortError";
      const message = cancelled ? $t("providerEditPage.diagnostics.interrupted") : error instanceof Error ? error.message : $t("common.unknownError");
      const failPending = (states: Record<number, QuickDiagnosticDisplay | undefined>, id: number) => {
        const previous = states[id];
        if (!cancelled || previous?.status === "queued" || previous?.status === "checking") states[id] = { ...previous, status: "error", message };
      };
      if (kind === "MODEL_QUICK" && target !== null) failPending(modelDiagnosticStates, target);
      if (kind === "CREDENTIAL_QUICK" && target !== null) failPending(credentialDiagnosticStates, target);
      if (kind === "ALL_MODELS") for (const model of provider.value?.models ?? []) {
        if (model.id !== null && modelDiagnosticStates[model.id]?.status === "queued") modelDiagnosticStates[model.id] = { status: "error", message };
      }
      if (kind === "ALL_CREDENTIALS") for (const credential of provider.value?.provider_credentials ?? []) {
        if (credentialDiagnosticStates[credential.id]?.status === "queued") credentialDiagnosticStates[credential.id] = { status: "error", message };
      }
      if (!cancelled) toastController.error($t("providerEditPage.diagnostics.startFailed"), message);
    }
  };

  watch(
    [provider, () => route.query.diagnostic, () => route.query.model_id],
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
    if (disposed) return;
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

  let runOwner: { id: number; account: number } | null = null;
  function finishRun() {
    const owner = runOwner;
    runOwner = null;
    if (owner && owner.account === currentAccountGeneration()) options.onSettled?.(owner.id);
  }
  watch(diagnostics.isRunning, running => {
    if (running && provider.value?.id) runOwner ??= { id: provider.value.id, account: currentAccountGeneration() };
    else if (!running) finishRun();
  }, { flush: "sync", immediate: true });
  function resetScope() {
    finishRun();
    ownerGeneration++;
    previewGeneration++;
    previewController?.abort();
    previewController = null;
    quickDialogOpen.value = false;
    quickDialogLoading.value = false;
    quickDialogError.value = null;
    quickPreview.value = null;
    advancedOpen.value = false;
    advancedModelId.value = null;
    referenceModelId.value = null;
    hostModelId.value = null;
    bindings.clear();
    for (const key of Object.keys(modelDiagnosticStates)) delete modelDiagnosticStates[Number(key)];
    for (const key of Object.keys(credentialDiagnosticStates)) delete credentialDiagnosticStates[Number(key)];
    diagnostics.cancelAll();
  }
  watch(() => provider.value?.id, resetScope, { flush: "sync" });
  const stopAccount = onAccountScopeChange(resetScope);
  window.addEventListener("pagehide", resetScope);
  onBeforeUnmount(() => {
    resetScope();
    disposed = true;
    stopAccount();
    window.removeEventListener("beforeunload", beforeUnload);
    window.removeEventListener("pagehide", resetScope);
  });
  return { diagnostics, channelDefinition, advancedOpen, advancedModel, openAdvanced,
    modelDiagnosticStates, credentialDiagnosticStates, modelDiagnosticsBusy, credentialDiagnosticsBusy,
    quickDialogOpen, quickDialogLoading, quickDialogError, quickPreview, quickEntryKind, quickTargetId,
    referenceModelId, hostModelId, referenceModelOptions, hostModelOptions,
    quickNeedsReferenceModel, quickNeedsHostModel, quickDialogLabel,
    openModelQuick, openCredentialQuick, openAllModels, openAllCredentials, startQuickDiagnostic };
}
