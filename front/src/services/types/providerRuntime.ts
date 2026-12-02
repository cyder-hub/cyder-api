export type ProviderRuntimeWindow = "15m" | "1h" | "6h" | "24h";
export type ProviderRuntimeLevel = "healthy" | "degraded" | "no_traffic";
export interface ProviderRuntimeItem {
  provider_id: number;
  request_count: number;
  success_count: number;
  error_count: number;
  cancelled_count: number;
  last_request_at: number | null;
  last_error_at: number | null;
}
export interface ProviderRuntimeSnapshot {
  items: ProviderRuntimeItem[];
  window: ProviderRuntimeWindow;
  generated_at: number;
}
export interface ProviderRuntimeListParams {
  window?: ProviderRuntimeWindow;
}
