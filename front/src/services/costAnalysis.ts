import { request } from "./http";
import type {
  CostAnalysisReconciliationRequest,
  CostAnalysisReconciliationResult,
  CostAnalysisStatus,
  CostAnalysisUsdBackfillRun,
  DashboardPeriodOverviewRequest,
  DashboardPeriodOverviewResponse,
} from "./types";

export const getCostAnalysisStatus = (signal?: AbortSignal): Promise<CostAnalysisStatus> =>
  request.get("/ai/manager/api/cost-analysis/status", { signal });

export const runCostAnalysisReconciliation = (
  payload: CostAnalysisReconciliationRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisReconciliationResult> =>
  request.post("/ai/manager/api/cost-analysis/reconciliation/run", payload, { signal });

export const startCostAnalysisUsdBackfill = (
  signal?: AbortSignal,
): Promise<CostAnalysisUsdBackfillRun> =>
  request.post("/ai/manager/api/cost-analysis/usd-backfill", {}, { signal });

export const getCostAnalysisUsdBackfillStatus = (
  signal?: AbortSignal,
): Promise<CostAnalysisUsdBackfillRun | null> =>
  request.get("/ai/manager/api/cost-analysis/usd-backfill", { signal });

export const getDashboardPeriodOverview = (
  payload: DashboardPeriodOverviewRequest,
  signal?: AbortSignal,
): Promise<DashboardPeriodOverviewResponse> =>
  request.post("/ai/manager/api/cost-analysis/dashboard-period", payload, { signal });
