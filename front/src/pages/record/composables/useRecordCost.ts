import { ref } from "vue";
import type { CostFactView, RequestEvidenceRuntime } from "@/services/types";
import {
  isCostRequestAbort,
  normalizeCostFactError,
} from "./costPresentation.ts";

export interface RequestRecordCostApi {
  getRequestCostFacts: (
    requestId: string,
    signal?: AbortSignal,
  ) => Promise<CostFactView>;
  getRequestEvidenceRuntime: (
    signal?: AbortSignal,
  ) => Promise<RequestEvidenceRuntime>;
}

export const useRecordCost = (
  translate: (key: string) => string,
  api: RequestRecordCostApi,
) => {
  const loading = ref(false);
  const error = ref<string | null>(null);
  const view = ref<CostFactView | null>(null);
  const runtimeLoading = ref(false);
  const runtimeError = ref<string | null>(null);
  const runtime = ref<RequestEvidenceRuntime | null>(null);
  const activeRequestId = ref("");

  let generation = 0;
  let viewController: AbortController | null = null;
  let runtimeController: AbortController | null = null;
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

  const loadRuntime = async (current = generation) => {
    runtimeController?.abort();
    runtimeController = new AbortController();
    runtimeLoading.value = true;
    runtimeError.value = null;
    try {
      const result = await api.getRequestEvidenceRuntime(runtimeController.signal);
      if (current !== generation) return;
      runtime.value = result;
    } catch (cause) {
      if (current !== generation || isCostRequestAbort(cause)) return;
      runtime.value = null;
      runtimeError.value = normalizeCostFactError(
        cause,
        translate("recordPage.cost.errors.runtime"),
      ).message;
    } finally {
      if (current === generation) runtimeLoading.value = false;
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
    await Promise.all([loadView(normalized, current), loadRuntime(current)]);
  };

  const retry = () =>
    activeRequestId.value ? load(activeRequestId.value, true) : Promise.resolve();

  const retryRuntime = () => loadRuntime(generation);

  const reset = () => {
    generation += 1;
    viewController?.abort();
    runtimeController?.abort();
    viewController = null;
    runtimeController = null;
    settledRequestId = "";
    activeRequestId.value = "";
    loading.value = false;
    error.value = null;
    view.value = null;
    runtimeLoading.value = false;
    runtimeError.value = null;
    runtime.value = null;
  };

  return {
    activeRequestId,
    error,
    loading,
    runtime,
    runtimeError,
    runtimeLoading,
    view,
    load,
    reset,
    retry,
    retryRuntime,
  };
};
