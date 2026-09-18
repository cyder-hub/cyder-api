import { request } from "./http";
import type {
  ModelDetailResponse,
  ModelItem,
  CreateModelPayload,
  LifecycleApplyPayload,
  LifecycleApplyResult,
  LifecyclePreviewData,
  ModelRateCardMutationResult,
  ModelSummaryItem,
  UpdateModelRateCardPayload,
  UpdateModelPayload,
} from "./types";
import { parseQuickPublishResult } from "./lifecycleContract";
import type { QuickPublishPayload, QuickPublishResult } from "./types";

export function getModelSummaryList(): Promise<ModelSummaryItem[]> {
  return request.get("/ai/manager/api/model/summary/list");
}

export function createModel(payload: CreateModelPayload): Promise<ModelItem> {
  return request.post("/ai/manager/api/model", payload);
}

export function updateModel(
  id: number | string,
  payload: UpdateModelPayload,
): Promise<void> {
  return request.put(`/ai/manager/api/model/${id}`, payload);
}

export async function quickPublishLogicalModel(
  id: number | string,
  payload: QuickPublishPayload,
): Promise<QuickPublishResult> {
  const result: unknown = await request.post(
    `/ai/manager/api/model/${id}/logical-model/quick-publish`,
    payload,
  );
  return parseQuickPublishResult(result);
}

export function previewModelDeletion(
  id: number | string,
): Promise<LifecyclePreviewData> {
  return request.post(`/ai/manager/api/model/${id}/deletion/preview`, {});
}

export function applyModelDeletion(
  id: number | string,
  payload: LifecycleApplyPayload,
): Promise<LifecycleApplyResult> {
  return request.post(
    `/ai/manager/api/model/${id}/deletion/apply`,
    payload,
  );
}

export function getModelDetail(
  id: number | string,
): Promise<ModelDetailResponse> {
  return request.get(`/ai/manager/api/model/${id}/detail`);
}

export function updateModelRateCard(
  id: number | string,
  payload: UpdateModelRateCardPayload,
): Promise<ModelRateCardMutationResult> {
  return request.put(`/ai/manager/api/model/${id}/rate-card`, payload);
}
