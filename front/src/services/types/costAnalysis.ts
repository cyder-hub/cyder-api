export interface CostAnalysisStatus {
  schema_version: number;
  projection_mode: string;
  accepting_background_work: boolean;
  generated_at: number;
}

export interface CostAnalysisReconciliationRequest {
  start_time: number;
  end_time: number;
  limit?: number;
}

export interface CostAnalysisReconciliationResult {
  counts: { pending: number; repaired: number; failed: number };
  generated_at: number;
}

export interface CostAnalysisUsdBackfillRun {
  run_id: string;
  status: string;
  scanned_count: number;
  succeeded_count: number;
  skipped_count: number;
  failed_count: number;
  started_at: number;
  finished_at: number;
}
