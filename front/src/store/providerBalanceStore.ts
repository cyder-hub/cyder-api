import { defineStore } from "pinia";
import { computed, ref, watch } from "vue";
import type { ProviderBalanceBatchResult, ProviderBalanceItemResult, ProviderBalanceQueryErrorCode } from "../services/types/index.ts";
import { useAuthStore } from "./authStore.ts";
import { useProviderStore } from "./providerStore.ts";

export type ProviderBalanceLoader = (signal: AbortSignal, providerId: number | null) => Promise<ProviderBalanceBatchResult>;
export interface AllowanceAttempt {
  completedAt: number;
  snapshotAt: number | null;
  stale: "QUERY_FAILED" | "PARTIAL" | "DIAGNOSTIC" | null;
  error: ProviderBalanceQueryErrorCode | null;
  failedItem: ProviderBalanceItemResult | null;
}
const loadProviderBalances: ProviderBalanceLoader = async (signal, providerId) =>
  (await import("../services/providers.ts")).queryProviderBalances(providerId, signal);

export const useProviderBalanceStore = defineStore("provider-balance", () => {
  // Last usable snapshots are independent of the latest attempt's failure.
  const itemsByProviderId = ref<Record<number, ProviderBalanceItemResult>>({});
  const attemptsByProviderId = ref<Record<number, AllowanceAttempt>>({});
  const batchStartedAt = ref<number | null>(null);
  const batchCompletedAt = ref<number | null>(null);
  const error = ref<"INTERNAL_ERROR" | null>(null);
  const activeScopes = ref<string[]>([]);
  const loading = computed(() => activeScopes.value.length > 0);
  const authStore = useAuthStore();
  const providerStore = useProviderStore();
  const providerEpochs = new Map<number, number>();
  const latestProviderSequence = new Map<number, number>();
  const providerActivityEpochs = new Map<number, number>();
  const inFlight = new Map<string, { promise: Promise<void>; controller: AbortController }>();
  let sequence = 0;
  let latestAllSequence = 0;
  let sessionGeneration = 0;
  const epoch = (id: number) => providerEpochs.get(id) ?? 0;
  const scopeKey = (id: number | null) => id === null ? "all" : `provider:${id}`;
  function knownIds() {
    return new Set([...providerStore.providers.map(provider => provider.id), ...Object.keys(itemsByProviderId.value).map(Number), ...Object.keys(attemptsByProviderId.value).map(Number)]);
  }
  function resultFor(providerId: number) {
    return itemsByProviderId.value[providerId] ?? attemptsByProviderId.value[providerId]?.failedItem ?? null;
  }
  function isLoading(providerId: number) {
    return activeScopes.value.includes("all") || activeScopes.value.includes(scopeKey(providerId));
  }
  function queryBalances(providerId: number | null = null, loader: ProviderBalanceLoader = loadProviderBalances): Promise<void> {
    const scope = scopeKey(providerId);
    const existing = inFlight.get(scope);
    if (existing) return existing.promise;
    const startedSequence = ++sequence;
    if (providerId === null) latestAllSequence = startedSequence;
    else latestProviderSequence.set(providerId, startedSequence);
    const capturedEpochs = new Map(providerEpochs);
    const capturedActivity = new Map(providerActivityEpochs);
    const capturedIds = providerId === null ? knownIds() : new Set([providerId]);
    const generation = sessionGeneration;
    const controller = new AbortController();
    activeScopes.value = [...activeScopes.value, scope];
    error.value = null;
    const accepts = (id: number) => generation === sessionGeneration && !controller.signal.aborted &&
      (capturedEpochs.get(id) ?? 0) === epoch(id) &&
      startedSequence >= (latestProviderSequence.get(id) ?? 0) && startedSequence >= latestAllSequence;
    function recordFailure(id: number, completedAt: number, code: ProviderBalanceQueryErrorCode, failedItem: ProviderBalanceItemResult | null) {
      attemptsByProviderId.value[id] = { completedAt, snapshotAt: attemptsByProviderId.value[id]?.snapshotAt ?? null, stale: "QUERY_FAILED", error: code, failedItem };
    }
    const request = Promise.resolve().then(() => loader(controller.signal, providerId)).then(batch => {
      if (generation !== sessionGeneration || controller.signal.aborted) return;
      const received = new Set<number>();
      for (const item of batch.items) {
        if ((providerId !== null && item.provider_id !== providerId) || !accepts(item.provider_id)) continue;
        const id = item.provider_id;
        received.add(id);
        if (item.provider_revision < (itemsByProviderId.value[id]?.provider_revision ?? 0)) continue;
        latestProviderSequence.set(id, startedSequence);
        if (item.status === "FAILED") {
          recordFailure(id, batch.completed_at, item.error?.code ?? item.keys.find(key => key.error)?.error?.code ?? item.keys.flatMap(key => key.metrics).find(metric => metric.error)?.error?.code ?? "INTERNAL_ERROR", item);
        } else {
          itemsByProviderId.value[id] = item;
          attemptsByProviderId.value[id] = { completedAt: batch.completed_at, snapshotAt: batch.completed_at, stale: (capturedActivity.get(id) ?? 0) !== (providerActivityEpochs.get(id) ?? 0) ? "DIAGNOSTIC" : item.status === "PARTIAL" ? "PARTIAL" : null, error: item.error?.code ?? null, failedItem: null };
        }
      }
      if (providerId === null) {
        for (const id of capturedIds) if (!received.has(id) && accepts(id)) {
          delete itemsByProviderId.value[id];
          delete attemptsByProviderId.value[id];
        }
        if (startedSequence === latestAllSequence) {
          batchStartedAt.value = batch.started_at;
          batchCompletedAt.value = batch.completed_at;
        }
      }
    }).catch(() => {
      if (generation !== sessionGeneration || controller.signal.aborted) return;
      if (providerId === null && startedSequence === latestAllSequence) error.value = "INTERNAL_ERROR";
      for (const id of capturedIds) if (accepts(id)) recordFailure(id, Date.now(), "INTERNAL_ERROR", null);
    }).finally(() => {
      if (inFlight.get(scope)?.promise !== request) return;
      inFlight.delete(scope);
      activeScopes.value = activeScopes.value.filter(value => value !== scope);
    });
    inFlight.set(scope, { promise: request, controller });
    return request;
  }
  function cancelScope(providerId: number | null) {
    const scope = scopeKey(providerId);
    inFlight.get(scope)?.controller.abort();
    inFlight.delete(scope);
    activeScopes.value = activeScopes.value.filter(value => value !== scope);
  }
  function invalidateProvider(providerId: number) {
    providerEpochs.set(providerId, epoch(providerId) + 1);
    cancelScope(providerId);
    delete itemsByProviderId.value[providerId];
    delete attemptsByProviderId.value[providerId];
  }
  function markStale(providerId: number) {
    providerActivityEpochs.set(providerId, (providerActivityEpochs.get(providerId) ?? 0) + 1);
    const attempt = attemptsByProviderId.value[providerId];
    if (attempt && itemsByProviderId.value[providerId]) attempt.stale = "DIAGNOSTIC";
  }
  function clearSession() {
    sessionGeneration += 1;
    for (const request of inFlight.values()) request.controller.abort();
    inFlight.clear();
    activeScopes.value = [];
    providerEpochs.clear();
    latestProviderSequence.clear();
    providerActivityEpochs.clear();
    latestAllSequence = 0;
    itemsByProviderId.value = {};
    attemptsByProviderId.value = {};
    batchStartedAt.value = null;
    batchCompletedAt.value = null;
    error.value = null;
  }
  watch(() => providerStore.balanceConfigurationEpoch, () => {
    const id = providerStore.lastBalanceConfigurationProviderId;
    if (id !== null) invalidateProvider(id);
  }, { flush: "sync" });
  watch(() => `${authStore.subject?.user_id ?? ""}:${authStore.subject?.role ?? ""}:${authStore.subject?.is_enabled ?? ""}`, () => clearSession(), { flush: "sync" });
  watch(() => authStore.lifecycle, lifecycle => { if (lifecycle === "anonymous") clearSession(); }, { flush: "sync" });
  // A function getter preserves the same in-flight Promise instead of Pinia rewrapping it as an action.
  return { itemsByProviderId, attemptsByProviderId, batchStartedAt, batchCompletedAt, loading, error, resultFor, isLoading, queryBalances: computed(() => queryBalances), cancelScope, invalidateProvider, markStale, clearSession };
});
