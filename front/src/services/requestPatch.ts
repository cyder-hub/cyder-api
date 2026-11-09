import { request } from "./http";
import type {
  ApiRequestContractId,
  RequestPatchExplainResponse,
  RequestPatchVariantInput,
  RequestPatchVariantAggregate,
  RequestPatchVariantListResponse,
} from "./types";

const providerBase = (providerId: number) =>
  `/api/admin/provider/${providerId}/request-patches`;
const modelBase = (providerId: number, modelId: number) =>
  `/api/admin/provider/${providerId}/models/${modelId}/request-patches`;

export function listProviderRequestPatchVariants(
  providerId: number,
  signal?: AbortSignal,
): Promise<RequestPatchVariantListResponse> {
  return request.get(providerBase(providerId), { signal });
}

export function listModelRequestPatchVariants(
  providerId: number,
  modelId: number,
  signal?: AbortSignal,
): Promise<RequestPatchVariantListResponse> {
  return request.get(modelBase(providerId, modelId), { signal });
}

export function createProviderRequestPatchVariant(
  providerId: number,
  payload: RequestPatchVariantInput,
): Promise<RequestPatchVariantAggregate> {
  return request.post(providerBase(providerId), payload);
}

export function replaceProviderRequestPatchVariant(
  providerId: number,
  variantId: number,
  payload: RequestPatchVariantInput,
): Promise<RequestPatchVariantAggregate> {
  return request.put(`${providerBase(providerId)}/${variantId}`, payload);
}

export function deleteProviderRequestPatchVariant(
  providerId: number,
  variantId: number,
): Promise<RequestPatchVariantAggregate> {
  return request.delete(`${providerBase(providerId)}/${variantId}`);
}

export function createModelRequestPatchVariant(
  providerId: number,
  modelId: number,
  payload: RequestPatchVariantInput,
): Promise<RequestPatchVariantAggregate> {
  return request.post(modelBase(providerId, modelId), payload);
}

export function replaceModelRequestPatchVariant(
  providerId: number,
  modelId: number,
  variantId: number,
  payload: RequestPatchVariantInput,
): Promise<RequestPatchVariantAggregate> {
  return request.put(`${modelBase(providerId, modelId)}/${variantId}`, payload);
}

export function deleteModelRequestPatchVariant(
  providerId: number,
  modelId: number,
  variantId: number,
): Promise<RequestPatchVariantAggregate> {
  return request.delete(`${modelBase(providerId, modelId)}/${variantId}`);
}

function explainParams(requestContract: ApiRequestContractId, suffix?: string | null, signal?: AbortSignal) {
  return {
    signal,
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
  signal?: AbortSignal,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `${providerBase(providerId)}/explain`,
    explainParams(requestContract, suffix, signal),
  );
}

export function explainModelRequestPatchVariants(
  providerId: number,
  modelId: number,
  requestContract: ApiRequestContractId,
  suffix?: string | null,
  signal?: AbortSignal,
): Promise<RequestPatchExplainResponse> {
  return request.get(
    `${modelBase(providerId, modelId)}/explain`,
    explainParams(requestContract, suffix, signal),
  );
}
