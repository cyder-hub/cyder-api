import { computed, onMounted, ref, watch, type Ref } from "vue";
import { useRoute, useRouter } from "vue-router";
import { useI18n } from "vue-i18n";

import * as modelService from "@/services/models";
import * as providerService from "@/services/providers";
import { normalizeError } from "@/utils/error";
import { toastController } from "@/services/uiFeedback";
import { normalizeLifecycleError } from "@/composables/lifecycleErrors";
import { classifyPublicNameImpact } from "@/composables/publicNameImpactViewModel";
import { usePublicNameDialog } from "@/composables/usePublicNameDialog";
import { useProviderStore } from "@/store/providerStore";
import { useModelStore } from "@/store/modelStore";
import type {
  ModelDetailResponse,
  ModelSourceConfigPayload,
  ModelSourceConfigSummary,
  ModelSourceExplain,
  UpstreamSource,
} from "@/services/types";
import type { EditingModelData } from "../types";
import {
  createSourceConfigDraft,
  sourceConfigPayloadEquals,
  toSourceConfigPayload,
  type SourceConfigDraft,
} from "@/components/model-source-config/sourceConfigViewModel";

export function useModelEdit(
  propsModelId?: Ref<number | null>,
  autoLoad = true,
) {
  const { t } = useI18n();
  const route = useRoute();
  const router = useRouter();
  const providerStore = useProviderStore();
  const modelStore = useModelStore();

  const modelId = computed(() =>
    propsModelId ? propsModelId.value : parseInt(route.params.id as string),
  );
  const isLoading = ref(true);
  const isSaving = ref(false);
  const modelDetail = ref<ModelDetailResponse | null>(null);
  const editingData = ref<EditingModelData | null>(null);
  const providerSources = ref<UpstreamSource[]>([]);
  const sourceConfigSummary = ref<ModelSourceConfigSummary | null>(null);
  const sourceConfigDraft = ref<SourceConfigDraft>(createSourceConfigDraft());
  const sourceConfigOriginal = ref<ModelSourceConfigPayload>(
    toSourceConfigPayload(sourceConfigDraft.value),
  );
  const isSourceConfigSaving = ref(false);
  const sourceConfigError = ref<string | null>(null);
  const sourceConfigExplain = ref<ModelSourceExplain | null>(null);
  let fetchSequence = 0;
  let rateCardRefreshSequence = 0;

  const currentProvider = computed(() =>
    providerStore.getProviderById(editingData.value?.provider_id),
  );

  const fetchData = async () => {
    const requestedModelId = modelId.value;
    if (requestedModelId === null || Number.isNaN(requestedModelId)) {
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: route.params.id }),
      );
      isLoading.value = false;
      return;
    }

    const requestSequence = ++fetchSequence;
    rateCardRefreshSequence += 1;
    try {
      isLoading.value = true;
      modelDetail.value = null;
      editingData.value = null;
      const [detail] = await Promise.all([
        modelService.getModelDetail(requestedModelId),
        providerStore.fetchProviders(),
      ]);

      if (
        requestSequence !== fetchSequence ||
        requestedModelId !== modelId.value
      ) {
        return;
      }

      modelDetail.value = detail;

      if (detail) {
        const providerDetail = await providerService.getProviderDetail(detail.model.provider_id);
        if (requestSequence !== fetchSequence || requestedModelId !== modelId.value) {
          return;
        }
        providerSources.value = providerDetail?.provider.upstream_sources ?? [];
        sourceConfigSummary.value = detail.source_config;
        sourceConfigDraft.value = createSourceConfigDraft(
          detail.source_config,
          providerSources.value,
        );
        sourceConfigOriginal.value = toSourceConfigPayload(sourceConfigDraft.value);
        sourceConfigError.value = null;
        sourceConfigExplain.value = null;
        editingData.value = {
          id: detail.model.id,
          revision: detail.model.revision,
          provider_id: detail.model.provider_id,
          public_name: detail.model.public_name,
          upstream_model_name: detail.model.upstream_model_name,
          model_kind: detail.model.model_kind,
          billing_mode: detail.model.billing_mode,
          is_enabled: detail.model.is_enabled,
          direct_access_enabled: detail.model.direct_access_enabled,
        };
      }
    } catch (error: unknown) {
      if (
        requestSequence !== fetchSequence ||
        requestedModelId !== modelId.value
      ) {
        return;
      }

      const normalizedError = normalizeError(error, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: requestedModelId }),
        normalizedError.message,
      );
    } finally {
      if (requestSequence === fetchSequence) {
        isLoading.value = false;
      }
    }
  };

  const refreshRateCard = async (): Promise<void> => {
    const requestedModelId = modelId.value;
    if (requestedModelId === null || Number.isNaN(requestedModelId)) return;
    const fullFetchSequence = fetchSequence;
    const requestSequence = ++rateCardRefreshSequence;
    try {
      const detail = await modelService.getModelDetail(requestedModelId);
      if (
        requestSequence !== rateCardRefreshSequence ||
        fullFetchSequence !== fetchSequence ||
        requestedModelId !== modelId.value ||
        !modelDetail.value
      ) {
        return;
      }
      modelDetail.value = {
        ...modelDetail.value,
        rate_card: detail.rate_card,
        billing_readiness: detail.billing_readiness,
      };
    } catch (error: unknown) {
      if (
        requestSequence !== rateCardRefreshSequence ||
        fullFetchSequence !== fetchSequence ||
        requestedModelId !== modelId.value
      ) {
        return;
      }
      const normalizedError = normalizeError(error, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: requestedModelId }),
        normalizedError.message,
      );
    }
  };

  const sourceConfigMutation = usePublicNameDialog(fetchData);

  const handleSaveModel = async (): Promise<boolean> => {
    if (!editingData.value || isSaving.value) return false;

    if (!editingData.value.public_name.trim()) {
      toastController.warn(t("modelEditPage.alert.nameRequired"));
      return false;
    }

    const payload = {
      expected_revision: editingData.value.revision,
      public_name: editingData.value.public_name,
      upstream_model_name:
        editingData.value.upstream_model_name || editingData.value.public_name,
      billing_mode: editingData.value.billing_mode,
      is_enabled: editingData.value.is_enabled,
      direct_access_enabled: editingData.value.direct_access_enabled,
    };

    isSaving.value = true;
    try {
      await modelService.updateModel(editingData.value.id, payload);
      let reloaded: ModelDetailResponse;
      try {
        reloaded = await modelService.getModelDetail(editingData.value.id);
      } catch (error: unknown) {
        const normalizedError = normalizeError(error, t("common.unknownError"));
        toastController.error(
          t("modelEditPage.alert.reloadAfterSaveFailed"),
          normalizedError.message,
        );
        return false;
      }
      if (!editingData.value || reloaded.model.id !== editingData.value.id) {
        return false;
      }
      modelDetail.value = reloaded;
      editingData.value = {
        ...editingData.value,
        revision: reloaded.model.revision,
        public_name: reloaded.model.public_name,
        upstream_model_name: reloaded.model.upstream_model_name,
        model_kind: reloaded.model.model_kind,
        billing_mode: reloaded.model.billing_mode,
        is_enabled: reloaded.model.is_enabled,
        direct_access_enabled: reloaded.model.direct_access_enabled,
      };
      toastController.success(t("modelEditPage.alert.updateSuccess"));
      void Promise.all([
        providerStore.fetchProviders(),
        modelStore.fetchModels(),
      ]).catch((error) => {
        console.error("Failed to refresh Model stores after saving:", error);
      });
      return true;
    } catch (error: unknown) {
      const normalizedError = normalizeError(error, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.saveFailed", {
          error: normalizedError.message,
        }),
      );
      return false;
    } finally {
      isSaving.value = false;
    }
  };

  const isSourceConfigDirty = computed(() =>
    !sourceConfigPayloadEquals(
      sourceConfigOriginal.value,
      toSourceConfigPayload(sourceConfigDraft.value),
    ),
  );

  const handleSaveSourceConfig = async (): Promise<boolean> => {
    if (!editingData.value || isSourceConfigSaving.value) return false;
    if (!isSourceConfigDirty.value) return true;

    const sourceConfig = toSourceConfigPayload(sourceConfigDraft.value);
    isSourceConfigSaving.value = true;
    sourceConfigError.value = null;
    try {
      const preview = await modelService.previewModelSourceConfig(
        editingData.value.id,
        sourceConfig,
      );
      const classification = classifyPublicNameImpact(preview.public_name_impact);

      const applyPreview = () =>
        modelService.applyModelSourceConfig(editingData.value!.id, {
          source_config: sourceConfig,
          contract_version: preview.public_name_impact.contract_version,
          state_fingerprint: preview.state_fingerprint,
        });

      if (classification === "DESTRUCTIVE") {
        await sourceConfigMutation.show({
          title: t("modelSourceConfig.impact.title"),
          description: t("modelSourceConfig.impact.description"),
          confirmLabel: t("modelSourceConfig.impact.confirm"),
          classification,
          preview: async () => {
            const next = await modelService.previewModelSourceConfig(
              editingData.value!.id,
              sourceConfig,
            );
            return {
              impact: next.public_name_impact,
              state_fingerprint: next.state_fingerprint,
            };
          },
          apply: (accepted) =>
            modelService.applyModelSourceConfig(editingData.value!.id, {
              source_config: sourceConfig,
              contract_version: accepted.impact.contract_version,
              state_fingerprint: accepted.state_fingerprint,
            }),
          onApplied: () => {
            toastController.success(t("modelSourceConfig.alert.saveSuccess"));
          },
          onCommitted: () => {
            toastController.warn(
              t("publicNameImpact.committedTitle"),
              t("publicNameImpact.committedDescription"),
            );
          },
        });
        return false;
      }

      const summary = await applyPreview();
      sourceConfigSummary.value = summary;
      sourceConfigDraft.value = createSourceConfigDraft(summary, providerSources.value);
      sourceConfigOriginal.value = toSourceConfigPayload(sourceConfigDraft.value);
      if (modelDetail.value) modelDetail.value = { ...modelDetail.value, source_config: summary };
      sourceConfigExplain.value = null;
      toastController.success(t("modelSourceConfig.alert.saveSuccess"));
      await Promise.all([providerStore.fetchProviders(), modelStore.fetchModels()]);
      return true;
    } catch (error: unknown) {
      const mutationError = normalizeLifecycleError(error, t("common.unknownError"));
      if (mutationError.committedRuntimeFailure) {
        await fetchData();
        toastController.warn(
          t("publicNameImpact.committedTitle"),
          t("publicNameImpact.committedDescription"),
        );
        return true;
      }
      const normalizedError = normalizeError(error, t("common.unknownError"));
      sourceConfigError.value = normalizedError.message;
      toastController.error(
        t("modelSourceConfig.alert.saveFailed", { error: normalizedError.message }),
      );
      return false;
    } finally {
      isSourceConfigSaving.value = false;
    }
  };

  const handleExplainSourceConfig = async (): Promise<void> => {
    if (!editingData.value) return;
    sourceConfigError.value = null;
    try {
      sourceConfigExplain.value = await modelService.getModelSourceExplain(
        editingData.value.id,
      );
    } catch (error: unknown) {
      const normalizedError = normalizeError(error, t("common.unknownError"));
      sourceConfigError.value = normalizedError.message;
      toastController.error(
        t("modelSourceConfig.alert.explainFailed", { error: normalizedError.message }),
      );
    }
  };

  const handleNavigateToModels = () => {
    void router.push("/model");
  };

  const handleNavigateToProviders = () => {
    void router.push("/provider");
  };

  watch(modelId, (newVal, oldVal) => {
    if (autoLoad && newVal !== oldVal) {
      void fetchData();
    }
  });

  onMounted(() => {
    if (autoLoad) {
      void fetchData();
    }
  });

  return {
    modelId,
    isLoading,
    isSaving,
    modelDetail,
    editingData,
    providerSources,
    sourceConfigSummary,
    sourceConfigDraft,
    isSourceConfigDirty,
    isSourceConfigSaving,
    sourceConfigError,
    sourceConfigExplain,
    sourceConfigMutation,
    currentProvider,
    fetchData,
    refreshRateCard,
    handleSaveModel,
    handleSaveSourceConfig,
    handleExplainSourceConfig,
    handleNavigateToModels,
    handleNavigateToProviders,
  };
}
