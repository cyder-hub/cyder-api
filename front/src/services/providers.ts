import { request } from "./http";
import type {
  ProviderCredentialReveal,
  ProviderCredentialSummary,
  ProviderBase,
  ChannelDefinition,
  ChannelConfig,
  ChannelSwitchPreview,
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
  ProviderSummaryItem,
  ProviderUpdatePayload,
} from "./types";

export function getProviderDetailList(): Promise<ProviderListItem[]> {
  return request("/ai/manager/api/provider/detail/list");
}

export function getProviderSummaryList(): Promise<ProviderSummaryItem[]> {
  return request.get("/ai/manager/api/provider/summary/list");
}

export function getChannelDefinitions(): Promise<ChannelDefinition[]> {
  return request.get("/ai/manager/api/provider/channel-definitions");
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

export function previewProviderChannelSwitch(
  providerId: number | string,
  targetChannelConfig: ChannelConfig,
): Promise<ChannelSwitchPreview> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/channel-switch/preview`,
    { target_channel_config: targetChannelConfig },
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
  payload: ProviderCheckPayload,
): Promise<ProviderCheckResponse> {
  return request.post(
    `/ai/manager/api/provider/${providerId}/check`,
    payload,
  );
}
