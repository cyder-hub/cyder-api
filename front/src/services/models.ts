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
  return request.get("/ai/manager/api/model/list");
}

export function createModel(payload: CreateModelPayload): Promise<ModelItem> {
  return request.post("/ai/manager/api/model", payload);
}

export function updateModel(
  id: number | string,
  payload: UpdateModelPayload,
): Promise<ModelItem> {
  return request.put(`/ai/manager/api/model/${id}`, payload);
}

export function deleteModel(
  id: number | string,
  expectedRevision: number,
): Promise<void> {
  return request.delete(`/ai/manager/api/model/${id}`, {
    data: { expected_revision: expectedRevision },
  });
}

export function getModelDetail(
  id: number | string,
): Promise<ModelDetailResponse> {
  return request.get(`/ai/manager/api/model/${id}`);
}

export function updateModelBillingProfile(
  id: number | string,
  scene: BillingScene,
  payload: UpdateModelBillingProfilePayload,
): Promise<ModelBillingProfile> {
  return request.put(
    `/ai/manager/api/model/${id}/billing-profile/${scene}`,
    payload,
  );
}
