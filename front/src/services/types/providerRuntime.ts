import type { RuntimeStateBackendStatus } from "./shared";
import type { TransformProviderApiDiagnosticsSignal } from "./records";
import type { UsageAggregate } from "./usage";
import type { ChannelApiId, ChannelType } from "./providers";

export type ProviderRuntimeWindow = "15m" | "1h" | "6h" | "24h";

export type ProviderRuntimeLevel = "healthy" | "degraded" | "no_traffic";

export type ProviderRuntimeStatusFilter =
  | "all"
  | "healthy"
  | "degraded"
  | "no_traffic";

export type ProviderRuntimeSortField =
  | "health"
  | "error_rate"
  | "latency"
  | "time_to_first_response_body"
  | "ttft"
  | "last_error_at"
  | "request_count";

export type SortDirection = "asc" | "desc";

export interface ProviderRuntimeStatusCodeStat {
  status_code: number;
  count: number;
}

export interface ProviderRuntimeItem {
  provider_id: number;
  provider_key: string;
  provider_name: string;
  provider_is_enabled: boolean;
  api_is_enabled: boolean;
  channel_api: { channel_type: ChannelType; api_id: ChannelApiId };
  channel_api_root: string;
  channel_use_proxy: boolean;
  enabled_model_count: number;
  enabled_provider_credential_count: number;
  runtime_level: ProviderRuntimeLevel;
  runtime_state_backend_degraded: boolean;
  runtime_state_backend_error: string | null;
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
  last_request_at: number | null;
  last_success_at: number | null;
  last_error_at: number | null;
  last_error_summary: string | null;
  status_code_breakdown: ProviderRuntimeStatusCodeStat[];
  transform_diagnostics: TransformProviderApiDiagnosticsSignal;
}

export interface ProviderRuntimeSummary {
  total_provider_count: number;
  enabled_provider_count: number;
  total_channel_api_count: number;
  enabled_channel_api_count: number;
  healthy_count: number;
  degraded_count: number;
  no_traffic_count: number;
  window: ProviderRuntimeWindow;
  generated_at: number;
  runtime_state_backend: RuntimeStateBackendStatus;
}

export interface ProviderRuntimeSnapshot {
  items: ProviderRuntimeItem[];
  summary: ProviderRuntimeSummary;
}

export interface ProviderRuntimeListParams {
  window?: ProviderRuntimeWindow;
  status?: ProviderRuntimeStatusFilter;
  search?: string;
  sort?: ProviderRuntimeSortField;
  direction?: SortDirection;
  only_enabled?: boolean;
}
