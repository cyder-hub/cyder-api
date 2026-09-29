import { request } from "./http";
import type {
  DashboardResponse,
  SystemOverviewStats,
  TodayRequestRecordStats,
  UsageMetric,
} from "./types";

export function getSystemOverview(): Promise<SystemOverviewStats> {
  return request.get("/api/admin/system/overview");
}

export function getTodayRecordStats(): Promise<TodayRequestRecordStats> {
  return request.get("/api/admin/system/today_record_stats");
}

export function getSystemDashboard(): Promise<DashboardResponse> {
  return request.get("/api/admin/system/dashboard");
}

export function getUsageStats(params: URLSearchParams): Promise<UsageMetric[]> {
  return request(`/api/admin/system/usage_stats?${params.toString()}`);
}
