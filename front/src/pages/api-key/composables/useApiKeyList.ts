import { computed, ref } from "vue";

import { normalizeError } from "@/utils/error";
import { useApiKeyStore } from "@/store/apiKeyStore";
import { useModelStore } from "@/store/modelStore";
import { useProviderStore } from "@/store/providerStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import type { AccountCurrency, ApiKeyRuntimeSnapshot } from "@/services/types";
import { queryCostAnalysis } from "@/services/costAnalysis";
import { buildApiKeySummaryCards } from "./apiKeyViewModel";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export function useApiKeyList(t: TranslateFn) {
  const apiKeyStore = useApiKeyStore();
  const modelStore = useModelStore();
  const providerStore = useProviderStore();
  const logicalModelStore = useLogicalModelStore();

  const loading = ref(true);
  const error = ref<string | null>(null);
  const todayCostById = ref(new Map<number, { amountMicros: number; currency: AccountCurrency }>());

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
    const start = new Date();
    start.setHours(0, 0, 0, 0);
    const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    const currencies = Array.from(
      new Set(apiKeys.value.map((key) => key.credit_account.currency_code)),
    );
    const results = await Promise.allSettled(
      currencies.map((currency) =>
        queryCostAnalysis({
          scope: {
            range: { start_time: start.getTime(), end_time: Date.now() },
            timezone,
            filters: { currency_code: currency },
          },
          interval: "DAY",
          top_n: 20,
        }),
      ),
    );
    const map = new Map<number, { amountMicros: number; currency: AccountCurrency }>();
    results.forEach((result, index) => {
      if (result.status !== "fulfilled") return;
      for (const row of result.value.top) {
        if (row.dimension !== "API_KEY" || !("id" in row)) continue;
        map.set(row.id, {
          amountMicros: row.known_cost_micros,
          currency: currencies[index],
        });
      }
    });
    todayCostById.value = map;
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
