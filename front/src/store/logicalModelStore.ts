import { ref } from "vue";
import { defineStore } from "pinia";

import * as logicalModelService from "@/services/logicalModels";
import { useModelStore } from "./modelStore";
import { useProviderStore } from "./providerStore";
import type {
  LogicalModelDetail,
  LogicalModelListQuery,
  ModelSummaryItem,
  ProviderSummaryItem,
} from "@/services/types";
import { normalizeError } from "@/utils/error";

export const useLogicalModelStore = defineStore("logical-model", () => {
  const modelStore = useModelStore();
  const providerStore = useProviderStore();
  const items = ref<LogicalModelDetail[]>([]);
  const models = ref<ModelSummaryItem[]>([]);
  const providers = ref<ProviderSummaryItem[]>([]);
  const loading = ref(false);
  const targetsLoading = ref(false);
  const error = ref<string | null>(null);
  const targetError = ref<string | null>(null);
  let listGeneration = 0;

  async function fetchList(query: LogicalModelListQuery = {}) {
    const generation = ++listGeneration;
    loading.value = true;
    error.value = null;
    try {
      const data = await logicalModelService.getLogicalModelList(query);
      if (generation === listGeneration) {
        items.value = data || [];
      }
      return data;
    } catch (cause) {
      const normalized = normalizeError(cause);
      if (generation === listGeneration) {
        error.value = normalized.message;
      }
      throw cause;
    } finally {
      if (generation === listGeneration) {
        loading.value = false;
      }
    }
  }

  async function fetchTargets() {
    targetsLoading.value = true;
    targetError.value = null;
    try {
      await Promise.all([
        modelStore.fetchModels(),
        providerStore.fetchProviders(),
      ]);
      models.value = modelStore.models;
      providers.value = providerStore.providers;
    } catch (cause) {
      const normalized = normalizeError(cause);
      targetError.value = normalized.message;
      throw cause;
    } finally {
      targetsLoading.value = false;
    }
  }

  function clearSession() {
    listGeneration += 1;
    items.value = [];
    models.value = [];
    providers.value = [];
    loading.value = false;
    targetsLoading.value = false;
    error.value = null;
    targetError.value = null;
  }

  return {
    items,
    models,
    providers,
    loading,
    targetsLoading,
    error,
    targetError,
    fetchList,
    fetchTargets,
    clearSession,
  };
});
