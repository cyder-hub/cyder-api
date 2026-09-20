import { computed, ref } from "vue";
import { defineStore } from "pinia";

import { normalizeError } from "@/utils/error";
import * as modelService from "@/services/models";
import { getProviderSummaryList } from "@/services/providers";
import type { ModelSummaryItem } from "@/services/types";
import {
  buildModelNameById,
  buildModelOptions,
  buildModelsByProviderId,
  getModelById as findModelById,
} from "./summaryViewModel";

export const useModelStore = defineStore("model", () => {
  const models = ref<ModelSummaryItem[]>([]);
  const loading = ref(false);
  const error = ref<string | null>(null);

  async function fetchModels() {
    loading.value = true;
    error.value = null;
    try {
      const [data, providers] = await Promise.all([
        modelService.getModelSummaryList(),
        getProviderSummaryList(),
      ]);
      const providerById = new Map(providers.map((provider) => [provider.id, provider]));
      models.value = (data || []).map((model) => {
        const provider = providerById.get(model.provider_id);
        return {
          ...model,
          provider_key: provider?.provider_key ?? "",
          provider_name: provider?.name ?? "",
          provider_enabled: provider?.is_enabled ?? false,
          provider_channel_type: provider?.channel_type ?? "OPENAI",
        };
      });
      return models.value;
    } catch (err) {
      const normalizedError = normalizeError(err);
      console.error("Failed to fetch model summaries:", normalizedError);
      error.value = normalizedError.message;
      throw normalizedError;
    } finally {
      loading.value = false;
    }
  }

  const modelOptions = computed(() =>
    buildModelOptions(models.value),
  );

  const modelNameById = computed(() => {
    return buildModelNameById(models.value);
  });

  const modelById = (modelId: number | string | null | undefined) =>
    findModelById(models.value, modelId);

  const modelsByProviderId = computed(() => {
    return buildModelsByProviderId(models.value);
  });

  return {
    models,
    loading,
    error,
    modelOptions,
    modelNameById,
    modelById,
    modelsByProviderId,
    fetchModels,
  };
});
