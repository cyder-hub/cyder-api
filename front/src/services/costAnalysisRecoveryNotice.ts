export const COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED =
  "COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED";
export const COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED =
  "COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED";

interface CostAnalysisProjectionStatus {
  mode: "READY" | "REBUILDING" | "REBUILD_FAILED";
  last_safe_error_code: string | null;
}

export function requiresCostAnalysisProjectionUpgrade(
  status: CostAnalysisProjectionStatus,
): boolean {
  return (
    status.mode === "REBUILD_FAILED" &&
    status.last_safe_error_code ===
      COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED
  );
}

export function requiresCostAnalysisProjectionRecovery(
  status: CostAnalysisProjectionStatus,
): boolean {
  return (
    requiresCostAnalysisProjectionUpgrade(status) ||
    (status.mode === "REBUILD_FAILED" &&
      status.last_safe_error_code ===
        COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED)
  );
}

let noticeClaimed = false;

export function claimCostAnalysisRecoveryNotice(
  status: CostAnalysisProjectionStatus,
): boolean {
  if (noticeClaimed || !requiresCostAnalysisProjectionRecovery(status)) {
    return false;
  }
  noticeClaimed = true;
  return true;
}

export function resetCostAnalysisRecoveryNotice(): void {
  noticeClaimed = false;
}
