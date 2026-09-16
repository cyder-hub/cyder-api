import { request } from "./http";
import type {
  ProviderCredentialReveal,
  ProviderCredentialSummary,
  ProviderBase,
  ProviderBootstrapPayload,
  ProviderBootstrapResponse,
  ProviderBalanceQueryOptions,
  ProviderBalanceBatchResult,
  ProviderCheckPayload,
  ProviderCheckResponse,
  ProviderCreatePayload,
  ProviderCredentialCreatePayload,
  ProviderCredentialUpdatePayload,
  ProviderListItem,
  LifecycleApplyPayload,
  LifecycleApplyResult,
  LifecyclePreviewData,
  SourceImpactAction,
  SourceImpactReport,
  PublicNameApplyPayload,
  ProviderSummaryItem,
  ProviderUpdatePayload,
  UpstreamSource,
  UpstreamSourcePayload,
  UpstreamSourceUpdatePayload,
} from "./types";

export function getProviderDetailList(): Promise<ProviderListItem[]> {
  return request("/ai/manager/api/provider/detail/list");
}

export function getProviderSummaryList(): Promise<ProviderSummaryItem[]> {
  return request.get("/ai/manager/api/provider/summary/list");
}

export function getProviderBalanceQueryOptions(): Promise<ProviderBalanceQueryOptions> {
  return request.get("/ai/manager/api/provider/balance-query/options");
}

export function queryProviderBalances(
  signal?: AbortSignal,
): Promise<ProviderBalanceBatchResult> {
  return request.post(
    "/ai/manager/api/provider/balances/query",
    {},
    signal ? { signal } : undefined,
  );
}

export function bootstrapProvider(
  payload: ProviderBootstrapPayload,
): Promise<ProviderBootstrapResponse> {
  return request.post("/ai/manager/api/provider/bootstrap", payload);
}

export function createProvider(payload: ProviderCreatePayload): Promise<ProviderBase> {
  return request.post("/ai/manager/api/provider", payload);
}

export function updateProvider(
  id: number | string,
  payload: ProviderUpdatePayload,
): Promise<ProviderBase> {
  return request.put(`/ai/manager/api/provider/${id}`, payload);
}

export function previewProviderDeletion(
  id: number | string,
): Promise<LifecyclePreviewData> {
  return request.post(`/ai/manager/api/provider/${id}/deletion/preview`, {});
}

export function applyProviderDeletion(
  id: number | string,
  payload: LifecycleApplyPayload,
): Promise<LifecycleApplyResult> {
  return request.post(
    `/ai/manager/api/provider/${id}/deletion/apply`,
    payload,
  );
}

export function getProviderDetail(
  id: number | string,
): Promise<ProviderListItem> {
  return request.get(`/ai/manager/api/provider/${id}/detail`);
}

export function createProviderSource(
  providerId: number | string,
  payload: UpstreamSourcePayload,
): Promise<UpstreamSource> {
  return request.post(`/ai/manager/api/provider/${providerId}/sources`, payload);
}

export function updateProviderSource(
  providerId: number | string,
  sourceId: number | string,
  payload: UpstreamSourceUpdatePayload,
): Promise<UpstreamSource> {
  return request.put(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}`,
    payload,
  );
}

export function previewProviderSourceDeletion(
  providerId: number | string,
  sourceId: number | string,
): Promise<SourceImpactReport> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/deletion/preview`,
    {},
  );
}

export function applyProviderSourceDeletion(
  providerId: number | string,
  sourceId: number | string,
  payload: PublicNameApplyPayload,
): Promise<void> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/deletion/apply`,
    payload,
  );
}

export function previewProviderSourceImpact(
  providerId: number | string,
  sourceId: number | string,
  action: SourceImpactAction,
): Promise<SourceImpactReport> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/model-impact`,
    { action },
  );
}

export function createProviderCredential(
  id: number | string,
  payload: ProviderCredentialCreatePayload,
): Promise<ProviderCredentialSummary> {
  return request.post(`/ai/manager/api/provider/${id}/credentials`, payload);
}

export function getProviderCredentials(id: number | string): Promise<ProviderCredentialSummary[]> {
  return request.get(`/ai/manager/api/provider/${id}/credentials`);
}

export function updateProviderCredential(
  id: number | string,
  credentialId: number | string,
  payload: ProviderCredentialUpdatePayload,
): Promise<ProviderCredentialSummary> {
  return request.put(`/ai/manager/api/provider/${id}/credentials/${credentialId}`, payload);
}

export function revealProviderCredential(
  id: number | string,
  credentialId: number | string,
): Promise<ProviderCredentialReveal> {
  return request.post(
    `/ai/manager/api/provider/${id}/credentials/${credentialId}/reveal`,
  );
}

export function deleteProviderCredential(
  id: number | string,
  credentialId: number | string,
): Promise<void> {
  return request.delete(
    `/ai/manager/api/provider/${id}/credentials/${credentialId}`,
  );
}

export function checkProviderConnection(
  providerId: number | string,
  sourceId: number | string,
  payload?: ProviderCheckPayload,
): Promise<ProviderCheckResponse> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/sources/${sourceId}/check`,
    payload || {},
  );
}
