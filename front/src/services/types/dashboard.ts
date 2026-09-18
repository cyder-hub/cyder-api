import type { RuntimeStateBackendStatus } from "./shared";
import type { ProviderRuntimeLevel } from "./providerRuntime";
import type { TransformDiagnosticsSummary } from "./records";
import type { UsageAggregate } from "./usage";

// ========== System / Dashboard Types ==========
export interface SystemOverviewStats {
  providers_count: number;
  models_count: number;
  provider_credentials_count: number;
  runtime_state_backend: RuntimeStateBackendStatus;
  task_supervision: TaskSupervision;
}

export interface TodayRequestRecordStats {
  requests_count: number;
  usage: UsageAggregate;
}

export type DashboardRuntimeWindow = "15m" | "1h" | "6h" | "24h";

export type SupervisedTaskId =
  | "request_evidence_persistence"
  | "request_evidence_post_commit"
  | "request_artifact_writer"
  | "request_artifact_reconciler"
  | "catalog_memory_cache_cleanup"
  | "api_key_governance_reconciliation"
  | "metrics_reconciliation"
  | "cost_analysis_reconciliation"
  | "fx_rate_refresh"
  | "credit_replenishment"
  | "credit_runtime_reconciliation"
  | "manager_session_cleanup";

export type SupervisedTaskPolicy = "CRITICAL" | "DEGRADABLE";

export type SupervisedTaskState =
  | "DISABLED"
  | "STARTING"
  | "RUNNING"
  | "DEGRADED"
  | "FAILED"
  | "STOPPING"
  | "STOPPED";

export type SupervisedTaskFailureCategory =
  | "TICK_FAILED"
  | "UNEXPECTED_RETURN"
  | "PANIC"
  | "JOIN_FAILED";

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
  api_key_count: number;
  enabled_api_key_count: number;
}

export interface DashboardTodayStats {
  request_count: number;
  success_count: number;
  error_count: number;
  success_rate: number | null;
  usage: UsageAggregate;
  avg_time_to_first_response_body_ms: number | null;
  time_to_first_response_body_sample_count: number;
  avg_ttft_ms: number | null;
  ttft_sample_count: number;
  avg_total_latency_ms: number | null;
  total_latency_sample_count: number;
  active_provider_count: number;
  active_model_count: number;
  active_api_key_count: number;
}

export interface DashboardRuntimeSummary {
  window: DashboardRuntimeWindow;
  generated_at: number;
  total_provider_count: number;
  enabled_provider_count: number;
  total_channel_api_count: number;
  enabled_channel_api_count: number;
  healthy_count: number;
  degraded_count: number;
  no_traffic_count: number;
}

export interface DashboardProviderSignalItem {
  provider_id: number;
  provider_key: string;
  provider_name: string;
  runtime_level: ProviderRuntimeLevel;
  request_count: number;
  error_count: number;
  success_rate: number | null;
  avg_total_latency_ms: number | null;
  last_error_at: number | null;
  last_error_summary: string | null;
}

export interface DashboardOperationalSignals {
  degraded_providers: DashboardProviderSignalItem[];
  top_error_providers: DashboardProviderSignalItem[];
}

export interface DashboardTopProviderItem {
  provider_id: number;
  provider_key: string;
  provider_name: string;
  request_count: number;
  success_count: number;
  error_count: number;
  usage: UsageAggregate;
  success_rate: number | null;
  avg_time_to_first_response_body_ms: number | null;
  time_to_first_response_body_sample_count: number;
  avg_ttft_ms: number | null;
  ttft_sample_count: number;
  avg_total_latency_ms: number | null;
  total_latency_sample_count: number;
}

export interface DashboardTopModelItem {
  provider_id: number;
  provider_key: string;
  model_id: number;
  public_name: string;
  upstream_model_name: string | null;
  request_count: number;
  usage: UsageAggregate;
}

export interface DashboardResponse {
  overview: DashboardOverviewStats;
  today: DashboardTodayStats;
  runtime: DashboardRuntimeSummary;
  runtime_state_backend: RuntimeStateBackendStatus;
  task_supervision: TaskSupervision;
  operational_signals: DashboardOperationalSignals;
  top_providers: DashboardTopProviderItem[];
  top_models: DashboardTopModelItem[];
  transform_diagnostics: TransformDiagnosticsSummary;
}

export interface DashboardKpiSection {
  today: DashboardTodayStats;
  runtime: DashboardRuntimeSummary;
}

export interface DashboardResourcesSection {
  overview: DashboardOverviewStats;
  today: DashboardTodayStats;
  runtime: DashboardRuntimeSummary;
  runtime_state_backend: RuntimeStateBackendStatus;
  task_supervision: TaskSupervision;
}

export interface DashboardOperationsSection {
  operational_signals: DashboardOperationalSignals;
  top_providers: DashboardTopProviderItem[];
  top_models: DashboardTopModelItem[];
  transform_diagnostics: TransformDiagnosticsSummary;
}

export interface UsageStatItem {
  provider_id: number | null;
  model_id: number | null;
  api_key_id: number | null;
  provider_key: string | null;
  public_name: string | null;
  upstream_model_name: string | null;
  api_key_name: string | null;
  group_key: string;
  group_label: string;
  group_detail: string | null;
  usage: UsageAggregate;
  request_count: number;
  success_count: number;
  error_count: number;
  success_rate: number | null;
  avg_time_to_first_response_body_ms: number | null;
  time_to_first_response_body_sample_count: number;
  avg_ttft_ms: number | null;
  ttft_sample_count: number;
  avg_total_latency_ms: number | null;
  total_latency_sample_count: number;
  is_other: boolean;
}

export interface UsageStatsPeriod {
  time: number;
  data: UsageStatItem[];
}
