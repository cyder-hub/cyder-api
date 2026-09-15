import { computed, onBeforeUnmount, ref, watch, type Ref } from "vue";

import { queryCreditAccountConsumption } from "../../../services/creditAccounts";
import type {
  CreditConsumptionAccount,
} from "../../../services/types";
import { normalizeError } from "../../../utils/error";

import {
  buildApiKeyConsumptionRange,
  buildApiKeyConsumptionRequest,
} from "./apiKeyConsumptionState";

export {
  API_KEY_CONSUMPTION_PERIODS,
  buildApiKeyConsumptionRange,
  buildApiKeyConsumptionRequest,
  buildCustomConsumptionRange,
  formatApiKeyConsumptionPicos,
} from "./apiKeyConsumptionState";
export type { ApiKeyConsumptionPeriod } from "./apiKeyConsumptionState";
import type { ApiKeyConsumptionPeriod } from "./apiKeyConsumptionState";

export function useApiKeyConsumption(apiKeyId: Ref<number | null>) {
  const period = ref<ApiKeyConsumptionPeriod>("last7");
  const customStart = ref("");
  const customEnd = ref("");
  const result = ref<CreditConsumptionAccount | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  let generation = 0;
  let controller: AbortController | null = null;

  const range = computed(() =>
    buildApiKeyConsumptionRange(
      period.value,
      customStart.value,
      customEnd.value,
    ),
  );

  async function load() {
    const id = apiKeyId.value;
    const selectedRange = range.value;
    const current = ++generation;
    controller?.abort();
    controller = null;
    result.value = null;
    error.value = null;
    if (id === null || selectedRange === null) return;

    const nextController = new AbortController();
    controller = nextController;
    loading.value = true;
    try {
      const response = await queryCreditAccountConsumption(
        buildApiKeyConsumptionRequest([id], selectedRange, timezone),
        nextController.signal,
      );
      if (current === generation) {
        result.value = response.items.find((item) => item.api_key_id === id) ?? null;
      }
    } catch (cause: unknown) {
      if (current === generation && !nextController.signal.aborted) {
        error.value = normalizeError(cause).message;
      }
    } finally {
      if (current === generation) loading.value = false;
    }
  }

  watch(
    [apiKeyId, period, customStart, customEnd],
    () => {
      void load();
    },
    { immediate: true },
  );
  onBeforeUnmount(() => {
    generation += 1;
    controller?.abort();
  });

  return {
    period,
    customStart,
    customEnd,
    range,
    result,
    loading,
    error,
    load,
  };
}
