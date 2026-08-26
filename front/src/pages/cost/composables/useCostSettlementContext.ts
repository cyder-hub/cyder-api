import { ref } from "vue";

import type { CostFactView, CreditSettlementView } from "@/services/types";

export interface CostSettlementContextApi {
  getRequestCostFacts(
    requestId: string,
    signal?: AbortSignal,
  ): Promise<CostFactView>;
}

export function useCostSettlementContext(
  api: CostSettlementContextApi,
) {
  const loading = ref(false);
  const failed = ref(false);
  const settlement = ref<CreditSettlementView | null>(null);
  let generation = 0;
  let controller: AbortController | null = null;

  async function load(requestId: string) {
    const normalized = requestId.trim();
    if (!normalized) {
      reset();
      return;
    }

    const current = ++generation;
    controller?.abort();
    controller = new AbortController();
    loading.value = true;
    failed.value = false;
    try {
      const view = await api.getRequestCostFacts(normalized, controller.signal);
      if (current !== generation) return;
      settlement.value = view.settlement;
    } catch (cause) {
      if (current !== generation || isAbort(cause, controller.signal)) return;
      settlement.value = null;
      failed.value = true;
    } finally {
      if (current === generation) loading.value = false;
    }
  }

  function reset() {
    generation += 1;
    controller?.abort();
    controller = null;
    loading.value = false;
    failed.value = false;
    settlement.value = null;
  }

  return { failed, loading, settlement, load, reset };
}

function isAbort(cause: unknown, signal: AbortSignal): boolean {
  if (signal.aborted) return true;
  return cause instanceof DOMException && cause.name === "AbortError";
}
