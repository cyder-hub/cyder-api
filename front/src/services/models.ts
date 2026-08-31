import { request } from "./http";
import type {
  ModelDetailResponse,
  ModelItem,
  CreateModelPayload,
  LifecycleApplyPayload,
  LifecycleApplyResult,
  LifecyclePreviewData,
  ModelRateCardMutationResult,
  ModelSourceConfigPayload,
  ModelSourceConfigApplyPayload,
  ModelSourceConfigMutationPreview,
  ModelSourceConfigSummary,
  ModelSourceExplain,
  ModelSummaryItem,
  PublishModelRateCardPayload,
  QuickCreateModelRateCardPayload,
  SetModelRateCardPayload,
  UnbindModelRateCardPayload,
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

export function getModelSourceConfig(
  id: number | string,
): Promise<ModelSourceConfigSummary> {
  return request.get(`/ai/manager/api/model/${id}/source-config`);
}

export function previewModelSourceConfig(
  id: number | string,
  payload: ModelSourceConfigPayload,
): Promise<ModelSourceConfigMutationPreview> {
  return request.post(`/ai/manager/api/model/${id}/source-config/preview`, payload);
}

export function applyModelSourceConfig(
  id: number | string,
  payload: ModelSourceConfigApplyPayload,
): Promise<ModelSourceConfigSummary> {
  return request.post(`/ai/manager/api/model/${id}/source-config/apply`, payload);
}

export function getModelSourceExplain(
  id: number | string,
): Promise<ModelSourceExplain> {
  return request.get(`/ai/manager/api/model/${id}/source-config/explain`);
}

export function setModelRateCard(
  id: number | string,
  payload: SetModelRateCardPayload,
): Promise<ModelRateCardMutationResult> {
  return request.put(`/ai/manager/api/model/${id}/rate-card-binding`, payload);
}

export function unbindModelRateCard(
  id: number | string,
  payload: UnbindModelRateCardPayload,
): Promise<ModelRateCardMutationResult> {
  return request.delete(`/ai/manager/api/model/${id}/rate-card-binding`, {
    data: payload,
  });
}

export function quickCreateModelRateCard(
  id: number | string,
  payload: QuickCreateModelRateCardPayload,
): Promise<ModelRateCardMutationResult> {
  return request.post(`/ai/manager/api/model/${id}/rate-card/quick-create`, payload);
}

export function publishModelRateCardDraftAndBind(
  id: number | string,
  payload: PublishModelRateCardPayload,
): Promise<ModelRateCardMutationResult> {
  return request.post(
    `/ai/manager/api/model/${id}/rate-card/publish-and-bind`,
    payload,
  );
}
