import { computed, ref } from "vue";

import * as fxRateService from "@/services/fxRates";
import type {
  FxCurrentRates,
  FxRateFact,
  FxRateStatus,
  FxRefreshResult,
  ManualFxRatePayload,
  ManualFxRateResult,
} from "@/services/types";
import { normalizeError } from "@/utils/error";
import { committedFxSourceRevision, fxStatePair, getFxHttpErrorCode } from "./fxRateState";

export function useFxRateData() {
  const status = ref<FxRateStatus | null>(null);
  const statusLoading = ref(false);
  const statusError = ref("");
  const currentRates = ref<FxCurrentRates | null>(null);
  const currentLoading = ref(false);
  const currentError = ref("");
  const facts = ref<FxRateFact[]>([]);
  const factsLoading = ref(false);
  const factsError = ref("");
  const nextCursor = ref<{ effectiveAt: number; id: number } | null>(null);
  let statusGeneration = 0;
  let currentGeneration = 0;
  let factGeneration = 0;

  const latestFact = computed(() =>
    status.value?.current_fact_id == null
      ? null
      : currentRates.value?.current?.id === status.value.current_fact_id
        ? currentRates.value.current
        : facts.value.find((fact) => fact.id === status.value?.current_fact_id) ?? null,
  );

  async function loadStatus() {
    const generation = ++statusGeneration;
    statusLoading.value = true;
    statusError.value = "";
    try {
      const result = await fxRateService.getFxRateStatus();
      if (generation === statusGeneration) status.value = result;
      return result;
    } catch (error: unknown) {
      if (generation === statusGeneration) {
        statusError.value = normalizeError(error).message;
      }
      throw error;
    } finally {
      if (generation === statusGeneration) statusLoading.value = false;
    }
  }

  async function loadCurrent() {
    const generation = ++currentGeneration;
    currentLoading.value = true;
    currentError.value = "";
    try {
      const result = await fxRateService.getCurrentFxRates();
      if (generation === currentGeneration) currentRates.value = result;
      return result;
    } catch (error: unknown) {
      if (generation === currentGeneration) {
        currentError.value = normalizeError(error).message;
      }
      throw error;
    } finally {
      if (generation === currentGeneration) currentLoading.value = false;
    }
  }

  async function loadFacts(append = false) {
    if (factsLoading.value) return;
    const generation = ++factGeneration;
    factsLoading.value = true;
    factsError.value = "";
    try {
      const page = await fxRateService.getFxRateFacts(
        append ? nextCursor.value : null,
      );
      if (generation !== factGeneration) return;
      const loaded = append ? [...facts.value, ...page.items] : page.items;
      facts.value = Array.from(
        new Map(loaded.map((fact) => [fact.id, fact])).values(),
      ).sort(
        (left, right) =>
          right.effective_at - left.effective_at || right.id - left.id,
      );
      nextCursor.value =
        page.next_cursor_effective_at !== null && page.next_cursor_id !== null
          ? {
              effectiveAt: page.next_cursor_effective_at,
              id: page.next_cursor_id,
            }
          : null;
    } catch (error: unknown) {
      if (generation === factGeneration) {
        factsError.value = normalizeError(error).message;
      }
      throw error;
    } finally {
      if (generation === factGeneration) factsLoading.value = false;
    }
  }

  async function loadAll() {
    await Promise.allSettled([loadStatus(), loadCurrent(), loadFacts()]);
  }

  async function ensureFactVisible(factId: number) {
    const loaded = facts.value.find((fact) => fact.id === factId);
    if (loaded) return loaded;
    const fact = await fxRateService.getFxRateFact(factId);
    facts.value = [...facts.value, fact].sort(
      (left, right) =>
        right.effective_at - left.effective_at || right.id - left.id,
    );
    return fact;
  }

  async function reconcile() {
    await Promise.allSettled([loadStatus(), loadCurrent(), loadFacts()]);
  }

  async function runMutation<T extends ManualFxRateResult | FxRefreshResult>(
    mutation: () => Promise<T>,
  ): Promise<T> {
    try {
      const result = await mutation();
      status.value = result.status;
      await reconcile();
      return result;
    } catch (error: unknown) {
      if (committedFxSourceRevision(error) !== null) await reconcile();
      else if (getFxHttpErrorCode(error) === 1524 || getFxHttpErrorCode(error) === 1525) {
        await reconcile();
      }
      throw error;
    }
  }

  function recordManual(payload: ManualFxRatePayload) {
    return runMutation(() => fxRateService.recordManualFxRate(payload));
  }

  function configureAutomatic(enabled: boolean) {
    if (!status.value) throw new Error("FX status is unavailable");
    const expected = fxStatePair(status.value);
    return runMutation(() =>
      fxRateService.configureAutomaticFxSource(
        expected,
        enabled,
      ),
    );
  }

  function refresh() {
    return runMutation(() => fxRateService.refreshFxRates());
  }

  return {
    status,
    statusLoading,
    statusError,
    currentRates,
    currentLoading,
    currentError,
    facts,
    factsLoading,
    factsError,
    nextCursor,
    latestFact,
    loadStatus,
    loadCurrent,
    loadFacts,
    loadAll,
    ensureFactVisible,
    recordManual,
    configureAutomatic,
    refresh,
  };
}
