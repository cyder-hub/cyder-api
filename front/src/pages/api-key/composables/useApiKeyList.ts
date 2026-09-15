import { computed, ref } from "vue";

import { normalizeError } from "@/utils/error";
import { useApiKeyStore } from "@/store/apiKeyStore";
import { useModelStore } from "@/store/modelStore";
import { useProviderStore } from "@/store/providerStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import { queryCreditAccountConsumption } from "@/services/creditAccounts";
import type {
  ApiKeyRuntimeSnapshot,
  CreditConsumptionAccount,
} from "@/services/types";
import {
  buildApiKeyConsumptionRequest,
} from "./apiKeyConsumption";
import { buildApiKeySummaryCards } from "./apiKeyViewModel";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export function useApiKeyList(t: TranslateFn) {
  const apiKeyStore = useApiKeyStore();
  const modelStore = useModelStore();
  const providerStore = useProviderStore();
  const logicalModelStore = useLogicalModelStore();

  const loading = ref(true);
  const error = ref<string | null>(null);
  const todayCostById = ref(new Map<number, CreditConsumptionAccount>());

  const apiKeys = computed(() => apiKeyStore.apiKeys);
  const runtimeSnapshots = computed(() => apiKeyStore.runtimeSnapshots);
  const logicalModels = computed(() => logicalModelStore.items);

  const runtimeById = computed(() => {
    const map = new Map<number, ApiKeyRuntimeSnapshot>();
    for (const snapshot of runtimeSnapshots.value) {
      map.set(snapshot.api_key_id, snapshot);
    }
    return map;
  });

  const summaryCards = computed(() =>
    buildApiKeySummaryCards(apiKeys.value, runtimeSnapshots.value, t),
  );

  async function fetchTodayCosts() {
    if (!apiKeys.value.length) {
      todayCostById.value = new Map();
      return;
    }
    const now = new Date();
    const start = new Date(now);
    start.setHours(0, 0, 0, 0);
    const response = await queryCreditAccountConsumption(
      buildApiKeyConsumptionRequest(
        apiKeys.value.map((key) => key.id),
        { start, end: now, interval: "hour" },
      ),
    );
    todayCostById.value = new Map(
      response.items.map((item) => [item.api_key_id, item]),
    );
  }

  async function fetchData(preferredSelectedId: number | null): Promise<number | null> {
    loading.value = true;
    error.value = null;
    try {
      await Promise.all([
        apiKeyStore.fetchApiKeys(),
        apiKeyStore.fetchRuntimeSnapshots(),
        providerStore.fetchProviders(),
        modelStore.fetchModels(),
        logicalModelStore.fetchList(),
      ]);
      await fetchTodayCosts().catch(() => {
        todayCostById.value = new Map();
      });

      if (!apiKeys.value.length) {
        return null;
      }

      return preferredSelectedId &&
        apiKeys.value.some((key) => key.id === preferredSelectedId)
        ? preferredSelectedId
        : apiKeys.value[0].id;
    } catch (err: unknown) {
      error.value = normalizeError(err, t("common.unknownError")).message;
      return null;
    } finally {
      loading.value = false;
    }
  }

  return {
    apiKeyStore,
    modelStore,
    providerStore,
    logicalModelStore,
    logicalModels,
    apiKeys,
    runtimeSnapshots,
    runtimeById,
    todayCostById,
    loading,
    error,
    summaryCards,
    fetchData,
  };
}
