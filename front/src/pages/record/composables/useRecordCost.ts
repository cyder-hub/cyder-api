import { ref } from "vue";
import type { CostFactView } from "@/services/types";
import {
  isCostRequestAbort,
  normalizeCostFactError,
} from "./costPresentation.ts";

export interface RequestRecordCostApi {
  getRequestCostFacts: (
    requestId: string,
    signal?: AbortSignal,
  ) => Promise<CostFactView>;
}

export const useRecordCost = (
  translate: (key: string) => string,
  api: RequestRecordCostApi,
) => {
  const loading = ref(false);
  const error = ref<string | null>(null);
  const view = ref<CostFactView | null>(null);
  const activeRequestId = ref("");

  let generation = 0;
  let viewController: AbortController | null = null;
  let settledRequestId = "";

  const loadView = async (requestId: string, current: number) => {
    viewController?.abort();
    viewController = new AbortController();
    loading.value = true;
    error.value = null;
    try {
      const result = await api.getRequestCostFacts(
        requestId,
        viewController.signal,
      );
      if (current !== generation || activeRequestId.value !== requestId) return;
      view.value = result;
      settledRequestId = requestId;
    } catch (cause) {
      if (current !== generation || isCostRequestAbort(cause)) return;
      view.value = null;
      error.value = normalizeCostFactError(
        cause,
        translate("recordPage.cost.errors.fetch"),
      ).message;
      settledRequestId = requestId;
    } finally {
      if (current === generation) loading.value = false;
    }
  };

  const load = async (requestId: string, force = false) => {
    const normalized = requestId.trim();
    if (!normalized) {
      reset();
      return;
    }
    if (!force && settledRequestId === normalized) return;

    const current = ++generation;
    const switching = activeRequestId.value !== normalized;
    activeRequestId.value = normalized;
    settledRequestId = "";
    if (switching) view.value = null;
    await loadView(normalized, current);
  };

  const retry = () =>
    activeRequestId.value ? load(activeRequestId.value, true) : Promise.resolve();

  const reset = () => {
    generation += 1;
    viewController?.abort();
    viewController = null;
    settledRequestId = "";
    activeRequestId.value = "";
    loading.value = false;
    error.value = null;
    view.value = null;
  };

  return {
    activeRequestId,
    error,
    loading,
    view,
    load,
    reset,
    retry,
  };
};
