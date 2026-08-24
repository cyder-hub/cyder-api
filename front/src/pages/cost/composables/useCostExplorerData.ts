import { computed, getCurrentInstance, onBeforeUnmount, ref } from "vue";

import type {
  CostAnalysisCsvDownload,
  CostAnalysisExportPreview,
  CostAnalysisQueryResponse,
  CostAnalysisRebuildResult,
  CostAnalysisReconciliationResult,
  CostAnalysisRequestsResponse,
  CostAnalysisScopeRequest,
  CostAnalysisStatus,
  CostAnalysisFacetsResponse,
} from "@/services/types";
import type { CostRouteState } from "./useCostRouteState.ts";
import {
  costAnalysisQueryFromRoute,
  costAnalysisRequestsFromRoute,
  costAnalysisScopeFromRoute,
} from "./useCostRouteState.ts";
import {
  isCostAnalysisAbort,
  normalizeCostAnalysisError,
  type CostAnalysisClientError,
} from "./costViewModel.ts";

export interface CostExplorerApi {
  getCostAnalysisStatus(signal?: AbortSignal): Promise<CostAnalysisStatus>;
  getCostAnalysisFacets(
    payload: { scope: CostAnalysisScopeRequest },
    signal?: AbortSignal,
  ): Promise<CostAnalysisFacetsResponse>;
  queryCostAnalysis(
    payload: ReturnType<typeof costAnalysisQueryFromRoute>,
    signal?: AbortSignal,
  ): Promise<CostAnalysisQueryResponse>;
  getCostAnalysisRequests(
    payload: ReturnType<typeof costAnalysisRequestsFromRoute>,
    signal?: AbortSignal,
  ): Promise<CostAnalysisRequestsResponse>;
  previewCostAnalysisExport(
    payload: { scope: CostAnalysisScopeRequest },
    signal?: AbortSignal,
  ): Promise<CostAnalysisExportPreview>;
  downloadCostAnalysisCsv(
    payload: { scope: CostAnalysisScopeRequest; filter_fingerprint: string },
    signal?: AbortSignal,
  ): Promise<CostAnalysisCsvDownload>;
  previewCostAnalysisReconciliation(
    payload: { range: CostAnalysisScopeRequest["range"]; limit: number },
    signal?: AbortSignal,
  ): Promise<CostAnalysisReconciliationResult>;
  runCostAnalysisReconciliation(
    payload: { range: CostAnalysisScopeRequest["range"]; limit: number },
    signal?: AbortSignal,
  ): Promise<CostAnalysisReconciliationResult>;
  rebuildCostAnalysisProjection(
    payload?: Record<string, never>,
    signal?: AbortSignal,
  ): Promise<CostAnalysisRebuildResult>;
}

export interface UseCostExplorerDataOptions {
  api: CostExplorerApi;
  fallbackError?: string;
}

const emptyError = () => ref<CostAnalysisClientError | null>(null);

export function useCostExplorerData(
  options: UseCostExplorerDataOptions,
) {
  const api = options.api;
  const fallbackError = options.fallbackError ?? "Cost Analysis operation failed";

  const status = ref<CostAnalysisStatus | null>(null);
  const facets = ref<CostAnalysisFacetsResponse | null>(null);
  const query = ref<CostAnalysisQueryResponse | null>(null);
  const requests = ref<CostAnalysisRequestsResponse | null>(null);
  const exportPreview = ref<CostAnalysisExportPreview | null>(null);
  const reconciliation = ref<CostAnalysisReconciliationResult | null>(null);
  const rebuild = ref<CostAnalysisRebuildResult | null>(null);

  const statusLoading = ref(false);
  const facetsLoading = ref(false);
  const queryLoading = ref(false);
  const requestsLoading = ref(false);
  const exportLoading = ref(false);
  const reconciliationLoading = ref(false);
  const rebuildLoading = ref(false);

  const statusError = emptyError();
  const facetsError = emptyError();
  const queryError = emptyError();
  const requestsError = emptyError();
  const exportError = emptyError();
  const reconciliationError = emptyError();
  const rebuildError = emptyError();

  let loadGeneration = 0;
  let loadController: AbortController | null = null;
  let requestGeneration = 0;
  let requestController: AbortController | null = null;
  let actionController: AbortController | null = null;

  function clearAnalysis(): void {
    facets.value = null;
    query.value = null;
    requests.value = null;
    facetsError.value = null;
    queryError.value = null;
    requestsError.value = null;
    facetsLoading.value = false;
    queryLoading.value = false;
    requestsLoading.value = false;
  }

  function clientError(error: unknown): CostAnalysisClientError {
    return normalizeCostAnalysisError(error, fallbackError);
  }

  async function load(state: CostRouteState): Promise<void> {
    const generation = ++loadGeneration;
    loadController?.abort();
    requestController?.abort();
    loadController = new AbortController();
    const signal = loadController.signal;
    statusLoading.value = true;
    statusError.value = null;
    clearAnalysis();
    try {
      const nextStatus = await api.getCostAnalysisStatus(signal);
      if (generation !== loadGeneration) return;
      status.value = nextStatus;
      if (nextStatus.mode !== "READY") return;

      facetsLoading.value = true;
      queryLoading.value = true;
      requestsLoading.value = true;
      const scope = costAnalysisScopeFromRoute(state);
      const [facetsResult, queryResult, requestsResult] = await Promise.allSettled([
        api.getCostAnalysisFacets({ scope }, signal),
        api.queryCostAnalysis(costAnalysisQueryFromRoute(state), signal),
        api.getCostAnalysisRequests(costAnalysisRequestsFromRoute(state), signal),
      ]);
      if (generation !== loadGeneration) return;

      if (facetsResult.status === "fulfilled") {
        facets.value = facetsResult.value;
      } else if (!isCostAnalysisAbort(facetsResult.reason)) {
        facetsError.value = clientError(facetsResult.reason);
      }
      if (queryResult.status === "fulfilled") {
        query.value = queryResult.value;
      } else if (!isCostAnalysisAbort(queryResult.reason)) {
        queryError.value = clientError(queryResult.reason);
      }
      if (requestsResult.status === "fulfilled") {
        requests.value = requestsResult.value;
      } else if (!isCostAnalysisAbort(requestsResult.reason)) {
        requestsError.value = clientError(requestsResult.reason);
      }
    } catch (error) {
      if (generation === loadGeneration && !isCostAnalysisAbort(error)) {
        status.value = null;
        statusError.value = clientError(error);
      }
    } finally {
      if (generation === loadGeneration) {
        statusLoading.value = false;
        facetsLoading.value = false;
        queryLoading.value = false;
        requestsLoading.value = false;
      }
    }
  }

  async function loadRequestPage(state: CostRouteState): Promise<void> {
    if (status.value?.mode !== "READY") return;
    const generation = ++requestGeneration;
    requestController?.abort();
    requestController = new AbortController();
    requestsLoading.value = true;
    requestsError.value = null;
    try {
      const page = await api.getCostAnalysisRequests(
        costAnalysisRequestsFromRoute(state),
        requestController.signal,
      );
      if (generation === requestGeneration) requests.value = page;
    } catch (error) {
      if (generation === requestGeneration && !isCostAnalysisAbort(error)) {
        requests.value = null;
        requestsError.value = clientError(error);
      }
    } finally {
      if (generation === requestGeneration) requestsLoading.value = false;
    }
  }

  function startAction(): AbortSignal {
    actionController?.abort();
    actionController = new AbortController();
    return actionController.signal;
  }

  async function previewExport(state: CostRouteState): Promise<void> {
    exportLoading.value = true;
    exportError.value = null;
    exportPreview.value = null;
    try {
      exportPreview.value = await api.previewCostAnalysisExport(
        { scope: costAnalysisScopeFromRoute(state) },
        startAction(),
      );
    } catch (error) {
      if (!isCostAnalysisAbort(error)) exportError.value = clientError(error);
    } finally {
      exportLoading.value = false;
    }
  }

  async function downloadExport(
    state: CostRouteState,
  ): Promise<CostAnalysisCsvDownload | null> {
    const preview = exportPreview.value;
    if (!preview) return null;
    exportLoading.value = true;
    exportError.value = null;
    try {
      return await api.downloadCostAnalysisCsv(
        {
          scope: costAnalysisScopeFromRoute(state),
          filter_fingerprint: preview.filter_fingerprint,
        },
        startAction(),
      );
    } catch (error) {
      if (!isCostAnalysisAbort(error)) exportError.value = clientError(error);
      return null;
    } finally {
      exportLoading.value = false;
    }
  }

  async function previewReconciliation(
    state: CostRouteState,
    limit = 500,
  ): Promise<void> {
    reconciliationLoading.value = true;
    reconciliationError.value = null;
    reconciliation.value = null;
    try {
      reconciliation.value = await api.previewCostAnalysisReconciliation(
        { range: state.range, limit },
        startAction(),
      );
    } catch (error) {
      if (!isCostAnalysisAbort(error)) {
        reconciliationError.value = clientError(error);
      }
    } finally {
      reconciliationLoading.value = false;
    }
  }

  async function runReconciliation(
    state: CostRouteState,
    limit = 500,
  ): Promise<boolean> {
    reconciliationLoading.value = true;
    reconciliationError.value = null;
    try {
      reconciliation.value = await api.runCostAnalysisReconciliation(
        { range: state.range, limit },
        startAction(),
      );
      await load(state);
      return true;
    } catch (error) {
      if (!isCostAnalysisAbort(error)) {
        reconciliationError.value = clientError(error);
      }
      return false;
    } finally {
      reconciliationLoading.value = false;
    }
  }

  async function startRebuild(state: CostRouteState): Promise<boolean> {
    rebuildLoading.value = true;
    rebuildError.value = null;
    rebuild.value = null;
    try {
      rebuild.value = await api.rebuildCostAnalysisProjection({}, startAction());
      await load(state);
      return true;
    } catch (error) {
      if (!isCostAnalysisAbort(error)) rebuildError.value = clientError(error);
      return false;
    } finally {
      rebuildLoading.value = false;
    }
  }

  function clearExport(): void {
    actionController?.abort();
    exportPreview.value = null;
    exportError.value = null;
    exportLoading.value = false;
  }

  function clearRecovery(): void {
    actionController?.abort();
    reconciliation.value = null;
    reconciliationError.value = null;
    rebuildError.value = null;
    reconciliationLoading.value = false;
    rebuildLoading.value = false;
  }

  function dispose(): void {
    loadGeneration += 1;
    requestGeneration += 1;
    loadController?.abort();
    requestController?.abort();
    actionController?.abort();
  }

  if (getCurrentInstance()) onBeforeUnmount(dispose);

  return {
    busy: computed(
      () =>
        statusLoading.value ||
        facetsLoading.value ||
        queryLoading.value ||
        requestsLoading.value,
    ),
    clearExport,
    clearRecovery,
    dispose,
    downloadExport,
    exportError,
    exportLoading,
    exportPreview,
    facets,
    facetsError,
    facetsLoading,
    load,
    loadRequestPage,
    previewExport,
    previewReconciliation,
    query,
    queryError,
    queryLoading,
    rebuild,
    rebuildError,
    rebuildLoading,
    reconciliation,
    reconciliationError,
    reconciliationLoading,
    requests,
    requestsError,
    requestsLoading,
    runReconciliation,
    startRebuild,
    status,
    statusError,
    statusLoading,
  };
}
