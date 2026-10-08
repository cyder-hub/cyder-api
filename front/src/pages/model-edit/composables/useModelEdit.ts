import { computed, onMounted, ref, watch, type Ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import { RouteName } from "@/router/route-names";

import * as modelService from "@/services/models";
import { toastController } from "@/services/uiFeedback";
import type { ModelDetailResponse } from "@/services/types";
import { useModelStore } from "@/store/modelStore";
import { useProviderStore } from "@/store/providerStore";
import { normalizeError } from "@/utils/error";
import type { EditingModelData } from "../types";
import { modelCommittedReceipt } from "./modelCommittedReceipt";
import { hydrateModelNames, modelNameError, normalizedModelNames } from "./modelNameState";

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
  let fetchSequence = 0;
  let rateCardRefreshSequence = 0;

  const currentProvider = computed(() =>
    providerStore.getProviderById(editingData.value?.provider_id),
  );

  function projectEditingData(detail: ModelDetailResponse): EditingModelData {
    return {
      id: detail.id,
      revision: detail.revision,
      provider_id: detail.provider_id,
      ...hydrateModelNames(detail),
      capabilities: [...detail.capabilities],
      default_image_tool_model_id: detail.default_image_tool_model_id,
      billing_profiles: [...detail.billing_profiles],
      is_enabled: detail.is_enabled,
      direct_access_enabled: detail.direct_access_enabled,
      channel_operations: [...detail.channel_operations],
    };
  }

  async function fetchData(): Promise<void> {
    const requestedModelId = modelId.value;
    if (requestedModelId === null || Number.isNaN(requestedModelId)) {
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: route.params.id }),
      );
      isLoading.value = false;
      return;
    }
    const sequence = ++fetchSequence;
    rateCardRefreshSequence += 1;
    isLoading.value = true;
    modelDetail.value = null;
    editingData.value = null;
    try {
      const [detail] = await Promise.all([
        modelService.getModelDetail(requestedModelId),
        providerStore.fetchProviders(),
      ]);
      if (sequence !== fetchSequence || requestedModelId !== modelId.value) return;
      modelDetail.value = detail;
      editingData.value = projectEditingData(detail);
    } catch (caught) {
      if (sequence !== fetchSequence || requestedModelId !== modelId.value) return;
      const error = normalizeError(caught, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: requestedModelId }),
        error.message,
      );
    } finally {
      if (sequence === fetchSequence) isLoading.value = false;
    }
  }

  async function refreshRateCard(): Promise<void> {
    const requestedModelId = modelId.value;
    if (requestedModelId === null || Number.isNaN(requestedModelId)) return;
    const fullSequence = fetchSequence;
    const sequence = ++rateCardRefreshSequence;
    try {
      const detail = await modelService.getModelDetail(requestedModelId);
      if (
        sequence !== rateCardRefreshSequence ||
        fullSequence !== fetchSequence ||
        requestedModelId !== modelId.value ||
        !modelDetail.value
      ) return;
      modelDetail.value = detail;
      if (editingData.value) {
        editingData.value.billing_profiles = [...detail.billing_profiles];
        editingData.value.channel_operations = [...detail.channel_operations];
      }
    } catch (caught) {
      const error = normalizeError(caught, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.loadDataFailed", { modelId: requestedModelId }),
        error.message,
      );
    }
  }

  async function handleSaveModel(): Promise<boolean> {
    const draft = editingData.value;
    if (!draft || isSaving.value) return false;
    const nameError = modelNameError(draft);
    if (nameError) {
      toastController.warn(t(`modelNaming.errors.${nameError}`));
      return false;
    }
    isSaving.value = true;
    try {
      await modelService.updateModel(draft.id, {
        expected_revision: draft.revision,
        ...normalizedModelNames(draft),
        capabilities: draft.capabilities,
        default_image_tool_model_id: draft.default_image_tool_model_id,
        is_enabled: draft.is_enabled,
        direct_access_enabled: draft.direct_access_enabled,
      });
      let reloaded: ModelDetailResponse;
      try {
        reloaded = await modelService.getModelDetail(draft.id);
      } catch (caught) {
        const error = normalizeError(caught, t("common.unknownError"));
        toastController.error(
          t("modelEditPage.alert.reloadAfterSaveFailed"),
          error.message,
        );
        return false;
      }
      modelDetail.value = reloaded;
      editingData.value = projectEditingData(reloaded);
      toastController.success(t("modelEditPage.alert.updateSuccess"));
      void Promise.all([
        providerStore.fetchProviders(),
        modelStore.fetchModels(),
      ]).catch(() => undefined);
      return true;
    } catch (caught) {
      const receipt = modelCommittedReceipt(caught);
      if (receipt?.resource_id === draft.id) {
        toastController.warn(t("modelEditPage.alert.committedSyncFailed"));
        try {
          const detail = await modelService.getModelDetail(receipt.resource_id);
          if (modelId.value === draft.id) {
            modelDetail.value = detail;
            editingData.value = projectEditingData(detail);
          }
        } catch {
          toastController.warn(t("modelEditPage.alert.committedReadFailed"));
        }
        void modelStore.fetchModels().catch(() => undefined);
        return false;
      }
      const error = normalizeError(caught, t("common.unknownError"));
      toastController.error(
        t("modelEditPage.alert.saveFailed", { error: error.message }),
      );
      return false;
    } finally {
      isSaving.value = false;
    }
  }

  function handleNavigateToModels(): void {
    void router.push({ name: RouteName.Model });
  }
  function handleNavigateToProviders(): void {
    void router.push({ name: RouteName.Provider });
  }

  watch(modelId, (next, previous) => {
    if (autoLoad && next !== previous) void fetchData();
  });
  onMounted(() => {
    void modelStore.fetchModels().catch(() => undefined);
    if (autoLoad) void fetchData();
  });

  return {
    modelId,
    isLoading,
    isSaving,
    modelDetail,
    editingData,
    currentProvider,
    modelStore,
    fetchData,
    refreshRateCard,
    handleSaveModel,
    handleNavigateToModels,
    handleNavigateToProviders,
  };
}
