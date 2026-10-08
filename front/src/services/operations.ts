import { request } from "./http.ts";
import type { OperationsSettings, OperationsSettingsUpdate, OperationsTestInput, OperationsTestReceipt, OperationsEvent, OperationsDelivery, OperationsPage, OperationsEventQuery, OperationsDeliveryQuery, OperationsEventCommand, OperationsEventReceipt } from "./types/operations.ts";

const settingsUrl = "/api/admin/operations/settings";
export function getOperationsSettings(signal?: AbortSignal): Promise<OperationsSettings> {
  return request.get(settingsUrl, { signal });
}
export function updateOperationsSettings(payload: OperationsSettingsUpdate, signal?: AbortSignal): Promise<OperationsSettings> {
  return request.put(settingsUrl, payload, { signal });
}
export function testOperationsSettings(payload: OperationsTestInput, signal?: AbortSignal): Promise<OperationsTestReceipt> {
  return request.post(`${settingsUrl}/test`, payload, { signal });
}
const eventsUrl = "/api/admin/operations/events", deliveriesUrl = "/api/admin/operations/deliveries";
export const listOperationsEvents = (params: OperationsEventQuery, signal?: AbortSignal): Promise<OperationsPage<OperationsEvent>> => request.get(eventsUrl, { params, signal });
export const getOperationsEvent = (id: string, signal?: AbortSignal): Promise<OperationsEvent> => request.get(`${eventsUrl}/${id}`, { signal });
export const listOperationsDeliveries = (params: OperationsDeliveryQuery, signal?: AbortSignal): Promise<OperationsPage<OperationsDelivery>> => request.get(deliveriesUrl, { params, signal });
export const getOperationsDelivery = (id: string, signal?: AbortSignal): Promise<OperationsDelivery> => request.get(`${deliveriesUrl}/${id}`, { signal });
export const commandOperationsEvent = (id: string, action: "silence" | "unsilence" | "resend", payload: OperationsEventCommand, signal?: AbortSignal): Promise<OperationsEventReceipt> => request.post(`${eventsUrl}/${id}/${action}`, payload, { signal });
