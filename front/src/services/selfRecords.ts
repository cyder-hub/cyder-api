import { request } from "./http";
import type { SelfRecordDetail, SelfRecordOptions, SelfRecordPage } from "./types/selfRecords";
import type { SelfRecordFilters } from "@/pages/account-record/recordState";

const BASE = "/api/me/request-records";

export function listSelfRecords(filters: SelfRecordFilters, cursor: string | null, signal?: AbortSignal,parent?:string): Promise<SelfRecordPage> {
  return request.get(BASE, { params: { ...filters, cursor, limit: 20 }, signal,_cyderPerformanceParent:parent });
}

export function listSelfRecordOptions(search: string, offset: number, signal?: AbortSignal, parent?: string): Promise<SelfRecordOptions> {
  return request.get(`${BASE}/filters`, { params: { search, offset, limit: 100 }, signal, _cyderPerformanceParent: parent });
}

export function getSelfRecordDetail(requestId: string, signal?: AbortSignal): Promise<SelfRecordDetail> {
  return request.get(`${BASE}/${encodeURIComponent(requestId)}`, { signal });
}
