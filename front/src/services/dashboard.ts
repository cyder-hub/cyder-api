import { request } from "./http";
import type {
  DashboardResponse,
  SystemOverviewStats,
  TodayRequestRecordStats,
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
