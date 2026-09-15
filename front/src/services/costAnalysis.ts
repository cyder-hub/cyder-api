import axios from "axios";

import { postRawManagerResponse, request } from "./http";
import { parseCostAnalysisExportFilename } from "./costAnalysisDownload";
import type {
  CostAnalysisCsvDownload,
  CostAnalysisExportPreview,
  CostAnalysisExportPreviewRequest,
  CostAnalysisExportRequest,
  CostAnalysisFacetsRequest,
  CostAnalysisFacetsResponse,
  CostAnalysisManagerError,
  CostAnalysisManagerErrorCode,
  CostAnalysisPeriodSummaryRequest,
  CostAnalysisPeriodSummaryResponse,
  CostAnalysisQueryRequest,
  CostAnalysisQueryResponse,
  CostAnalysisRebuildRequest,
  CostAnalysisRebuildResult,
  CostAnalysisReconciliationRequest,
  CostAnalysisReconciliationResult,
  CostAnalysisRequestsRequest,
  CostAnalysisRequestsResponse,
  CostAnalysisStatus,
  CostAnalysisUsdBackfillRequest,
  CostUsdBackfillRun,
} from "./types";

export {
  COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED,
  requiresCostAnalysisProjectionUpgrade,
} from "./costAnalysisRecoveryNotice";

const COST_ANALYSIS_BASE = "/ai/manager/api/cost-analysis";

const MANAGER_ERROR_CODES = new Set<number>([
  1001, 1100, 1431, 1432, 1433, 1434, 1435, 1436, 1517, 1518, 1519, 1520,
  1521, 1522, 1523, 1524,
]);

export class CostAnalysisDownloadError extends Error {
  readonly code: CostAnalysisManagerErrorCode;
  readonly status: number;

  constructor(error: CostAnalysisManagerError, status: number) {
    super(error.msg);
    this.name = "CostAnalysisDownloadError";
    this.code = error.code;
    this.status = status;
  }
}

function responseHeader(headers: unknown, name: string): string {
  const headerBag = headers as {
    get?: (headerName: string) => unknown;
    [key: string]: unknown;
  };
  if (typeof headerBag?.get === "function") {
    const value = headerBag.get(name);
    return typeof value === "string" ? value : "";
  }
  const value = headerBag?.[name] ?? headerBag?.[name.toLowerCase()];
  return typeof value === "string" ? value : "";
}

function parseContentLength(value: string): number | null {
  if (!/^[0-9]+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : null;
}

function isManagerError(value: unknown): value is CostAnalysisManagerError {
  if (!value || typeof value !== "object") return false;
  const candidate = value as { code?: unknown; msg?: unknown };
  return (
    typeof candidate.code === "number" &&
    MANAGER_ERROR_CODES.has(candidate.code) &&
    typeof candidate.msg === "string"
  );
}

async function decodeDownloadError(error: unknown): Promise<never> {
  if (axios.isAxiosError(error) && error.response) {
    const { data, status } = error.response;
    let payload: unknown = data;
    if (data instanceof Blob) {
      try {
        payload = JSON.parse(await data.text());
      } catch {
        payload = null;
      }
    }
    if (typeof payload === "string") {
      try {
        payload = JSON.parse(payload);
      } catch {
        payload = null;
      }
    }
    if (isManagerError(payload)) {
      throw new CostAnalysisDownloadError(payload, status);
    }
  }
  throw error;
}

export function getCostAnalysisStatus(
  signal?: AbortSignal,
): Promise<CostAnalysisStatus> {
  return request.get(`${COST_ANALYSIS_BASE}/status`, { signal });
}

export function getCostAnalysisFacets(
  payload: CostAnalysisFacetsRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisFacetsResponse> {
  return request.post(`${COST_ANALYSIS_BASE}/facets`, payload, { signal });
}

export function queryCostAnalysis(
  payload: CostAnalysisQueryRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisQueryResponse> {
  return request.post(`${COST_ANALYSIS_BASE}/query`, payload, { signal });
}

export function getCostAnalysisPeriodSummary(
  payload: CostAnalysisPeriodSummaryRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisPeriodSummaryResponse> {
  return request.post(`${COST_ANALYSIS_BASE}/period-summary`, payload, { signal });
}

export function getCostAnalysisRequests(
  payload: CostAnalysisRequestsRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisRequestsResponse> {
  return request.post(`${COST_ANALYSIS_BASE}/requests`, payload, { signal });
}

export function previewCostAnalysisExport(
  payload: CostAnalysisExportPreviewRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisExportPreview> {
  return request.post(`${COST_ANALYSIS_BASE}/export/preview`, payload, {
    signal,
  });
}

export async function downloadCostAnalysisCsv(
  payload: CostAnalysisExportRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisCsvDownload> {
  try {
    const response = await postRawManagerResponse<Blob>(
      `${COST_ANALYSIS_BASE}/export`,
      payload,
      { responseType: "blob", signal },
    );
    return {
      blob: response.data,
      filename: parseCostAnalysisExportFilename(
        responseHeader(response.headers, "content-disposition"),
      ),
      content_type:
        responseHeader(response.headers, "content-type") ||
        "text/csv; charset=utf-8",
      content_length: parseContentLength(
        responseHeader(response.headers, "content-length"),
      ),
    };
  } catch (error) {
    return decodeDownloadError(error);
  }
}

export function previewCostAnalysisReconciliation(
  payload: CostAnalysisReconciliationRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisReconciliationResult> {
  return request.post(
    `${COST_ANALYSIS_BASE}/reconciliation/preview`,
    payload,
    { signal },
  );
}

export function runCostAnalysisReconciliation(
  payload: CostAnalysisReconciliationRequest,
  signal?: AbortSignal,
): Promise<CostAnalysisReconciliationResult> {
  return request.post(`${COST_ANALYSIS_BASE}/reconciliation/run`, payload, {
    signal,
  });
}

export function rebuildCostAnalysisProjection(
  payload: CostAnalysisRebuildRequest = {},
  signal?: AbortSignal,
): Promise<CostAnalysisRebuildResult> {
  return request.post(`${COST_ANALYSIS_BASE}/rebuild`, payload, { signal });
}

export function startCostAnalysisUsdBackfill(
  payload: CostAnalysisUsdBackfillRequest = {},
  signal?: AbortSignal,
): Promise<CostUsdBackfillRun> {
  return request.post(`${COST_ANALYSIS_BASE}/usd-backfill`, payload, { signal });
}

export function getCostAnalysisUsdBackfillStatus(
  signal?: AbortSignal,
): Promise<CostUsdBackfillRun | null> {
  return request.get(`${COST_ANALYSIS_BASE}/usd-backfill`, { signal });
}
