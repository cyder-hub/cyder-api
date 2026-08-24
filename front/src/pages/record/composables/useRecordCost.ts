import { ref } from "vue";
import type {
  CostFactHistory,
  RequestEvidenceRuntime,
  RerateCostFactPayload,
  RerateCostFactResult,
} from "@/services/types";
import {
  isCostRequestAbort,
  normalizeCostFactError,
  validateRerateReason,
} from "./costPresentation.ts";

export interface RequestRecordCostApi {
  getRequestCostFacts: (
    requestId: string,
    signal?: AbortSignal,
  ) => Promise<CostFactHistory>;
  rerateRequestCostFacts: (
    requestId: string,
    payload: RerateCostFactPayload,
    signal?: AbortSignal,
  ) => Promise<RerateCostFactResult>;
  getRequestEvidenceRuntime: (
    signal?: AbortSignal,
  ) => Promise<RequestEvidenceRuntime>;
}

export const useRecordCost = (
  translate: (key: string) => string,
  api: RequestRecordCostApi,
) => {
  const historyLoading = ref(false);
  const historyError = ref<string | null>(null);
  const history = ref<CostFactHistory | null>(null);
  const runtimeLoading = ref(false);
  const runtimeError = ref<string | null>(null);
  const runtime = ref<RequestEvidenceRuntime | null>(null);
  const rerateLoading = ref(false);
  const rerateError = ref<string | null>(null);
  const rerateUnavailable = ref(false);
  const rerateOutcome = ref<"CREATED" | "REUSED" | null>(null);
  const activeRequestId = ref("");

  let generation = 0;
  let historyController: AbortController | null = null;
  let runtimeController: AbortController | null = null;
  let rerateController: AbortController | null = null;
  let settledRequestId = "";

  const loadHistory = async (requestId: string, current: number) => {
    historyController?.abort();
    historyController = new AbortController();
    historyLoading.value = true;
    historyError.value = null;
    try {
      const result = await api.getRequestCostFacts(
        requestId,
        historyController.signal,
      );
      if (current !== generation || activeRequestId.value !== requestId) return;
      history.value = result;
      settledRequestId = requestId;
    } catch (error) {
      if (current !== generation || isCostRequestAbort(error)) return;
      history.value = null;
      historyError.value = normalizeCostFactError(
        error,
        translate("recordPage.cost.errors.fetch"),
      ).message;
      settledRequestId = requestId;
    } finally {
      if (current === generation) historyLoading.value = false;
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
    } catch (error) {
      if (current !== generation || isCostRequestAbort(error)) return;
      runtime.value = null;
      runtimeError.value = normalizeCostFactError(
        error,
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
    rerateController?.abort();
    rerateLoading.value = false;
    rerateError.value = null;
    rerateUnavailable.value = false;
    rerateOutcome.value = null;
    if (switching) history.value = null;
    await Promise.all([loadHistory(normalized, current), loadRuntime(current)]);
  };

  const retry = () =>
    activeRequestId.value ? load(activeRequestId.value, true) : Promise.resolve();

  const retryRuntime = () => loadRuntime(generation);

  const rerate = async (reason: string) => {
    const requestId = activeRequestId.value;
    const validation = validateRerateReason(reason);
    if (!requestId || validation) return { validation, result: null };

    const current = generation;
    rerateController?.abort();
    rerateController = new AbortController();
    rerateLoading.value = true;
    rerateError.value = null;
    rerateUnavailable.value = false;
    rerateOutcome.value = null;
    try {
      const result = await api.rerateRequestCostFacts(
        requestId,
        { reason: reason.trim() },
        rerateController.signal,
      );
      if (current !== generation || activeRequestId.value !== requestId) {
        return { validation: null, result: null };
      }
      history.value = result;
      settledRequestId = requestId;
      rerateOutcome.value = result.created ? "CREATED" : "REUSED";
      await loadRuntime(current);
      return { validation: null, result };
    } catch (error) {
      if (current === generation && !isCostRequestAbort(error)) {
        const normalized = normalizeCostFactError(
          error,
          translate("recordPage.cost.errors.rerate"),
        );
        rerateError.value = normalized.message;
        rerateUnavailable.value = normalized.unavailableEvidence;
      }
      return { validation: null, result: null };
    } finally {
      if (current === generation) rerateLoading.value = false;
    }
  };

  const clearRerateState = () => {
    rerateError.value = null;
    rerateUnavailable.value = false;
  };

  const reset = () => {
    generation += 1;
    historyController?.abort();
    runtimeController?.abort();
    rerateController?.abort();
    historyController = null;
    runtimeController = null;
    rerateController = null;
    settledRequestId = "";
    activeRequestId.value = "";
    historyLoading.value = false;
    historyError.value = null;
    history.value = null;
    runtimeLoading.value = false;
    runtimeError.value = null;
    runtime.value = null;
    rerateLoading.value = false;
    rerateError.value = null;
    rerateUnavailable.value = false;
    rerateOutcome.value = null;
  };

  return {
    activeRequestId,
    history,
    historyError,
    historyLoading,
    runtime,
    runtimeError,
    runtimeLoading,
    rerateError,
    rerateLoading,
    rerateOutcome,
    rerateUnavailable,
    clearRerateState,
    load,
    rerate,
    reset,
    retry,
    retryRuntime,
  };
};
