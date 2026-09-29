import { request } from "./http";
import type {
  ModelDetailResponse,
  ModelItem,
  CapabilityModelView,
  CreateModelPayload,
  BillingScene,
  ModelBillingProfile,
  UpdateModelBillingProfilePayload,
  UpdateModelPayload,
} from "./types";

export function getModelSummaryList(): Promise<CapabilityModelView[]> {
  return request.get("/api/admin/model/list");
}

export function createModel(payload: CreateModelPayload): Promise<ModelItem> {
  return request.post("/api/admin/model", payload);
}

export function updateModel(
  id: number | string,
  payload: UpdateModelPayload,
): Promise<ModelItem> {
  return request.put(`/api/admin/model/${id}`, payload);
}

export function deleteModel(
  id: number | string,
  expectedRevision: number,
): Promise<void> {
  return request.delete(`/api/admin/model/${id}`, {
    data: { expected_revision: expectedRevision },
  });
}

export function getModelDetail(
  id: number | string,
): Promise<ModelDetailResponse> {
  return request.get(`/api/admin/model/${id}`);
}

export function updateModelBillingProfile(
  id: number | string,
  scene: BillingScene,
  payload: UpdateModelBillingProfilePayload,
): Promise<ModelBillingProfile> {
  return request.put(
    `/api/admin/model/${id}/billing-profile/${scene}`,
    payload,
  );
}
