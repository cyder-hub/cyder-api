import { request } from "./http";
import type {
  CreatePricingSchedulePayload, PricingScheduleDetail, PricingScheduleListPage,
  PricingSchedulePreview, PublishPricingSchedulePayload, UpdatePricingSchedulePayload,
} from "./types/pricingSchedules";
import type { SchedulePayload } from "@/pages/pricing-schedule/composables/scheduleEditor";

const BASE = "/ai/manager/api/pricing-schedule";

export function listPricingSchedules(query: { page?: number; page_size?: number; name?: string; include_archived?: boolean } = {}, signal?: AbortSignal): Promise<PricingScheduleListPage> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) if (value !== undefined && value !== "") params.set(key, String(value));
  return request.get(`${BASE}/list${params.size ? `?${params}` : ""}`, { signal });
}
export function getPricingSchedule(id: number, signal?: AbortSignal): Promise<PricingScheduleDetail> {
  return request.get(`${BASE}/${id}`, { signal });
}
export function createPricingSchedule(payload: CreatePricingSchedulePayload): Promise<PricingScheduleDetail> {
  return request.post(`${BASE}/`, payload);
}
export function updatePricingSchedule(id: number, payload: UpdatePricingSchedulePayload): Promise<PricingScheduleDetail> {
  return request.put(`${BASE}/${id}`, payload);
}
export function publishPricingSchedule(id: number, payload: PublishPricingSchedulePayload): Promise<PricingScheduleDetail> {
  return request.post(`${BASE}/${id}/version`, payload);
}
export function cancelPricingScheduleVersion(id: number, versionId: number, expectedRevision: number, reason: string): Promise<PricingScheduleDetail> {
  return request.post(`${BASE}/${id}/version/${versionId}/cancel`, { expected_revision: expectedRevision, reason });
}
export function previewPricingScheduleDraft(pricingAt: number, payload: SchedulePayload): Promise<PricingSchedulePreview> {
  return request.post(`${BASE}/preview`, { pricing_at: pricingAt, payload, version_id: null });
}
export function previewPricingScheduleVersion(pricingAt: number, versionId: number): Promise<PricingSchedulePreview> {
  return request.post(`${BASE}/preview`, { pricing_at: pricingAt, payload: null, version_id: versionId });
}
