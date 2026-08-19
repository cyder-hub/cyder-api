import { request } from "./http";
import type {
  DashboardResponse,
  SystemOverviewStats,
  TodayRequestRecordStats,
  UsageStatsPeriod,
} from "./types";

export function getSystemOverview(): Promise<SystemOverviewStats> {
  return request.get("/ai/manager/api/system/overview");
}

export function getTodayRecordStats(): Promise<TodayRequestRecordStats> {
  return request.get("/ai/manager/api/system/today_record_stats");
}

export function getSystemDashboard(): Promise<DashboardResponse> {
  return request.get("/ai/manager/api/system/dashboard");
}

export function getUsageStats(params: URLSearchParams): Promise<UsageStatsPeriod[]> {
  return request(`/ai/manager/api/system/usage_stats?${params.toString()}`);
}
