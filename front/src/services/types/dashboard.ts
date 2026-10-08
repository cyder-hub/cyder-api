import type { RuntimeStateBackendStatus } from "./shared";
import type { TransformDiagnosticsSummary } from "./records";

export type SupervisedTaskId =
  | "request_evidence_persistence"
  | "request_evidence_post_commit"
  | "request_artifact_writer"
  | "request_artifact_reconciler"
  | "catalog_memory_cache_cleanup"
  | "metrics_reconciliation"
  | "cost_analysis_reconciliation"
  | "fx_rate_refresh"
  | "credit_replenishment"
  | "credit_runtime_reconciliation"
  | "manager_session_cleanup"
  | "ops_event_evaluation"
  | "ops_notification_delivery";
export type SupervisedTaskPolicy = "CRITICAL" | "DEGRADABLE";
export type SupervisedTaskState = "DISABLED" | "STARTING" | "RUNNING" | "DEGRADED" | "FAILED" | "STOPPING" | "STOPPED";
export type SupervisedTaskFailureCategory = "TICK_FAILED" | "UNEXPECTED_RETURN" | "PANIC" | "JOIN_FAILED";
export interface TaskSupervisionSummary {
  total: number;
  disabled: number;
  running: number;
  degraded: number;
  failed: number;
  stopping: number;
  stopped: number;
}
export interface SupervisedTask {
  task_id: SupervisedTaskId;
  policy: SupervisedTaskPolicy;
  state: SupervisedTaskState;
  started_at: number | null;
  last_success_at: number | null;
  last_failure_at: number | null;
  failure_category: SupervisedTaskFailureCategory | null;
}
export interface TaskSupervision {
  evaluated_at: number;
  summary: TaskSupervisionSummary;
  tasks: SupervisedTask[];
}
export interface DashboardOverviewStats {
  provider_count: number;
  enabled_provider_count: number;
  model_count: number;
  enabled_model_count: number;
  provider_credential_count: number;
  enabled_provider_credential_count: number;
  user_count: number;
  enabled_user_count: number;
}
export interface RequestStat {
  request_count: number;
  success_count: number;
  error_count: number;
  cancelled_count: number;
}
export interface ProviderRuntimeMetric {
  provider_id: number;
  request_count: number;
  success_count: number;
  error_count: number;
  cancelled_count: number;
  last_request_at: number | null;
  last_error_at: number | null;
}
export interface UsageMetric {
  measure: string;
  direction: string;
  modality: string;
  cache_kind: string;
  purpose: string;
  accounting_scope: string;
  known_quantity_sum: number;
  known_count: number;
  unknown_count: number;
  partial_fact_count: number;
  non_final_fact_count: number;
}
export interface SystemOverviewStats extends DashboardOverviewStats {
  runtime_state_backend: RuntimeStateBackendStatus;
  task_supervision: TaskSupervision;
}
export type TodayRequestRecordStats = RequestStat;
export interface DashboardResponse {
  overview: DashboardOverviewStats;
  today: RequestStat;
  provider_runtime: ProviderRuntimeMetric[];
  runtime_state_backend: RuntimeStateBackendStatus;
  transform_diagnostics: TransformDiagnosticsSummary;
  task_supervision: TaskSupervision;
  generated_at: number;
}
