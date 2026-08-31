import { request } from "./http";
import type {
  ModelRequestPatchOverviewResponse,
  RequestPatchExplainResponse,
  RequestPatchMutationApplyPayload,
  RequestPatchMutationPreview,
  RequestPatchMutationPreviewPayload,
  RequestPatchVariantAggregate,
  RequestPatchVariantListResponse,
} from "./types";

export function listSourceRequestPatchVariants(
  providerId: number,
  sourceId: number,
): Promise<RequestPatchVariantListResponse> {
  return request.get(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/request_patch`,
  );
}

export function previewSourceRequestPatchMutation(
  providerId: number,
  sourceId: number,
  payload: RequestPatchMutationPreviewPayload,
): Promise<RequestPatchMutationPreview> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/request_patch/preview`,
    payload,
  );
}

export function applySourceRequestPatchMutation(
  providerId: number,
  sourceId: number,
  payload: RequestPatchMutationApplyPayload,
): Promise<RequestPatchVariantAggregate> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/request_patch/apply`,
    payload,
  );
}

export function explainSourceRequestPatchVariants(
  providerId: number,
  sourceId: number,
  suffix?: string | null,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/request_patch/explain`,
    suffix ? { params: { suffix } } : undefined,
  );
}

export function listModelRequestPatchOverview(
  modelId: number,
): Promise<ModelRequestPatchOverviewResponse> {
  return request.get(`/ai/manager/api/model/${modelId}/request_patch`);
}

export function listModelSourceRequestPatchVariants(
  modelId: number,
  sourceId: number,
): Promise<RequestPatchVariantListResponse> {
  return request.get(
    `/ai/manager/api/model/${modelId}/sources/${sourceId}/request_patch`,
  );
}

export function previewModelSourceRequestPatchMutation(
  modelId: number,
  sourceId: number,
  payload: RequestPatchMutationPreviewPayload,
): Promise<RequestPatchMutationPreview> {
  return request.post(
    `/ai/manager/api/model/${modelId}/sources/${sourceId}/request_patch/preview`,
    payload,
  );
}

export function applyModelSourceRequestPatchMutation(
  modelId: number,
  sourceId: number,
  payload: RequestPatchMutationApplyPayload,
): Promise<RequestPatchVariantAggregate> {
  return request.post(
    `/ai/manager/api/model/${modelId}/sources/${sourceId}/request_patch/apply`,
    payload,
  );
}

export function explainModelSourceRequestPatchVariants(
  modelId: number,
  sourceId: number,
  suffix?: string | null,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `/ai/manager/api/model/${modelId}/sources/${sourceId}/request_patch/explain`,
    suffix ? { params: { suffix } } : undefined,
  );
}
