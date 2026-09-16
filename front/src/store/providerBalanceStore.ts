import { defineStore } from "pinia";
import { ref, watch } from "vue";

import type {
  ProviderBalanceBatchResult,
  ProviderBalanceItemResult,
} from "../services/types/index.ts";
import { normalizeError } from "../utils/error.ts";
import { useAuthStore } from "./authStore.ts";
import { useProviderStore } from "./providerStore.ts";

export type ProviderBalanceLoader = (
  signal: AbortSignal,
) => Promise<ProviderBalanceBatchResult>;

const loadProviderBalances: ProviderBalanceLoader = async (signal) => {
  const providerService = await import("../services/providers.ts");
  return providerService.queryProviderBalances(signal);
};

export const useProviderBalanceStore = defineStore("provider-balance", () => {
  const itemsByProviderId = ref<Record<number, ProviderBalanceItemResult>>({});
  const batchStartedAt = ref<number | null>(null);
  const batchCompletedAt = ref<number | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);

  const authStore = useAuthStore();
  const providerStore = useProviderStore();
  const providerEpochs = new Map<number, number>();
  let requestGeneration = 0;
  let inFlight: Promise<void> | null = null;
  let activeController: AbortController | null = null;

  function currentProviderEpoch(providerId: number): number {
    return providerEpochs.get(providerId) ?? 0;
  }

  function queryBalances(
    loader: ProviderBalanceLoader = loadProviderBalances,
  ): Promise<void> {
    if (inFlight) return inFlight;

    const generation = ++requestGeneration;
    const capturedEpochs = new Map(providerEpochs);
    const controller = new AbortController();
    activeController = controller;
    loading.value = true;
    error.value = null;

    const request = loader(controller.signal)
      .then((batch) => {
        if (generation !== requestGeneration) return;
        const next: Record<number, ProviderBalanceItemResult> = {};
        for (const item of batch.items) {
          const captured = capturedEpochs.get(item.provider_id) ?? 0;
          if (captured === currentProviderEpoch(item.provider_id)) {
            next[item.provider_id] = item;
          }
        }
        itemsByProviderId.value = next;
        batchStartedAt.value = batch.started_at;
        batchCompletedAt.value = batch.completed_at;
        error.value = null;
      })
      .catch((cause: unknown) => {
        if (generation !== requestGeneration) return;
        error.value = normalizeError(cause).message;
      })
      .finally(() => {
        if (generation !== requestGeneration || inFlight !== request) return;
        loading.value = false;
        activeController = null;
        inFlight = null;
      });
    inFlight = request;
    return request;
  }

  function invalidateProvider(providerId: number) {
    providerEpochs.set(providerId, currentProviderEpoch(providerId) + 1);
    if (itemsByProviderId.value[providerId] !== undefined) {
      const next = { ...itemsByProviderId.value };
      delete next[providerId];
      itemsByProviderId.value = next;
    }
  }

  function clearSession() {
    requestGeneration += 1;
    activeController?.abort();
    activeController = null;
    inFlight = null;
    providerEpochs.clear();
    itemsByProviderId.value = {};
    batchStartedAt.value = null;
    batchCompletedAt.value = null;
    loading.value = false;
    error.value = null;
  }

  watch(
    () => providerStore.balanceConfigurationEpoch,
    () => {
      const providerId = providerStore.lastBalanceConfigurationProviderId;
      if (providerId !== null) invalidateProvider(providerId);
    },
    { flush: "sync" },
  );
  watch(
    () => authStore.lifecycle,
    (lifecycle) => {
      if (lifecycle === "anonymous") clearSession();
    },
    { flush: "sync" },
  );

  return {
    itemsByProviderId,
    batchStartedAt,
    batchCompletedAt,
    loading,
    error,
    queryBalances,
    invalidateProvider,
    clearSession,
  };
});
