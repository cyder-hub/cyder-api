import { request } from "./http";
import type {
  ApiRequestContractId,
  RequestPatchExplainResponse,
  RequestPatchMutationApplyPayload,
  RequestPatchMutationPreview,
  RequestPatchMutationPreviewPayload,
  RequestPatchVariantAggregate,
  RequestPatchVariantListResponse,
} from "./types";

const providerBase = (providerId: number) =>
  `/ai/manager/api/provider/${providerId}/request-patches`;
const modelBase = (providerId: number, modelId: number) =>
  `/ai/manager/api/provider/${providerId}/models/${modelId}/request-patches`;

export function listProviderRequestPatchVariants(
  providerId: number,
): Promise<RequestPatchVariantListResponse> {
  return request.get(providerBase(providerId));
}

export function listModelRequestPatchVariants(
  providerId: number,
  modelId: number,
): Promise<RequestPatchVariantListResponse> {
  return request.get(modelBase(providerId, modelId));
}

export function previewProviderRequestPatchMutation(
  providerId: number,
  payload: RequestPatchMutationPreviewPayload,
): Promise<RequestPatchMutationPreview> {
  return request.post(`${providerBase(providerId)}/preview`, payload);
}

export function previewModelRequestPatchMutation(
  providerId: number,
  modelId: number,
  payload: RequestPatchMutationPreviewPayload,
): Promise<RequestPatchMutationPreview> {
  return request.post(`${modelBase(providerId, modelId)}/preview`, payload);
}

export function applyProviderRequestPatchMutation(
  providerId: number,
  payload: RequestPatchMutationApplyPayload,
): Promise<RequestPatchVariantAggregate> {
  return request.post(`${providerBase(providerId)}/apply`, payload);
}

export function applyModelRequestPatchMutation(
  providerId: number,
  modelId: number,
  payload: RequestPatchMutationApplyPayload,
): Promise<RequestPatchVariantAggregate> {
  return request.post(`${modelBase(providerId, modelId)}/apply`, payload);
}

function explainParams(requestContract: ApiRequestContractId, suffix?: string | null) {
  return {
    params: {
      request_contract: requestContract,
      ...(suffix ? { suffix } : {}),
    },
  };
}

export function explainProviderRequestPatchVariants(
  providerId: number,
  requestContract: ApiRequestContractId,
  suffix?: string | null,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `${providerBase(providerId)}/explain`,
    explainParams(requestContract, suffix),
  );
}

export function explainModelRequestPatchVariants(
  providerId: number,
  modelId: number,
  requestContract: ApiRequestContractId,
  suffix?: string | null,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `${modelBase(providerId, modelId)}/explain`,
    explainParams(requestContract, suffix),
  );
}
