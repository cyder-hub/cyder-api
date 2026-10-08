import { request } from "./http";
import { approvalRequestConfig } from "./managerReauth";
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
  ProviderSummaryItem,
  ProviderUpdatePayload,
  ModelDiscoveryResponse,
  ImportModelsResponse,
} from "./types";

export function getProviderDetailList(): Promise<ProviderListItem[]> {
  return request("/api/admin/provider/detail/list");
}

export function getProviderSummaryList(signal?: AbortSignal): Promise<ProviderSummaryItem[]> {
  return request.get("/api/admin/provider/summary/list", { signal });
}

export function getChannelDefinitions(signal?: AbortSignal): Promise<ChannelDefinition[]> {
  return request.get("/api/admin/provider/channel-definitions", { signal });
}

export function getProviderBalanceQueryOptions(): Promise<ProviderBalanceQueryOptions> {
  return request.get("/api/admin/provider/balance-query/options");
}

export function queryProviderBalances(
  signal?: AbortSignal,
): Promise<ProviderBalanceBatchResult> {
  return request.post(
    "/api/admin/provider/balances/query",
    {},
    signal ? { signal } : undefined,
  );
}

export function bootstrapProvider(
  payload: ProviderBootstrapPayload,
): Promise<ProviderBootstrapResponse> {
  return request.post("/api/admin/provider/bootstrap", payload);
}

export function createProvider(payload: ProviderCreatePayload): Promise<ProviderBase> {
  return request.post("/api/admin/provider", payload);
}

export function updateProvider(
  id: number | string,
  payload: ProviderUpdatePayload,
): Promise<ProviderBase> {
  return request.put(`/api/admin/provider/${id}`, payload);
}

export function deleteProvider(id: number | string): Promise<void> {
  return request.delete(`/api/admin/provider/${id}`);
}

export function getProviderDetail(
  id: number | string,
  signal?: AbortSignal,
): Promise<ProviderListItem> {
  return request.get(`/api/admin/provider/${id}/detail`, signal ? { signal } : undefined);
}

export function readProviderModelDirectory(id: number | string, credentialId: number, signal?: AbortSignal): Promise<ModelDiscoveryResponse> {
  return request.post(`/api/admin/provider/${id}/model-discovery`, { credential_id: credentialId }, signal ? { signal } : undefined);
}

export function importProviderModels(id: number | string, revision: number, upstreamIds: string[], signal?: AbortSignal): Promise<ImportModelsResponse> {
  return request.post(`/api/admin/provider/${id}/models/import`, { expected_provider_revision: revision, upstream_ids: upstreamIds }, signal ? { signal } : undefined);
}

export function previewProviderChannelSwitch(
  providerId: number | string,
  targetChannelConfig: ChannelConfig,
): Promise<ChannelSwitchPreview> {
  return request.post(
    `/api/admin/provider/${providerId}/channel-switch/preview`,
    { target_channel_config: targetChannelConfig },
  );
}

export function createProviderCredential(
  id: number | string,
  payload: ProviderCredentialCreatePayload,
): Promise<ProviderCredentialSummary> {
  return request.post(`/api/admin/provider/${id}/credentials`, payload);
}

export function getProviderCredentials(id: number | string, signal?: AbortSignal): Promise<ProviderCredentialSummary[]> {
  return request.get(`/api/admin/provider/${id}/credentials`, { signal });
}

export function updateProviderCredential(
  id: number | string,
  credentialId: number | string,
  payload: ProviderCredentialUpdatePayload,
): Promise<ProviderCredentialSummary> {
  return request.put(`/api/admin/provider/${id}/credentials/${credentialId}`, payload);
}

export function revealProviderCredential(
  id: number | string,
  credentialId: number | string,
  approvalTicket: string,
): Promise<ProviderCredentialReveal> {
  return request.post(
    `/api/admin/provider/${id}/credentials/${credentialId}/reveal`,
    undefined,
    approvalRequestConfig(approvalTicket),
  );
}

export function deleteProviderCredential(
  id: number | string,
  credentialId: number | string,
): Promise<void> {
  return request.delete(
    `/api/admin/provider/${id}/credentials/${credentialId}`,
  );
}

export function checkProviderConnection(
  providerId: number | string,
  payload: ProviderCheckPayload,
): Promise<ProviderCheckResponse> {
  return request.post(
    `/api/admin/provider/${providerId}/check`,
    payload,
  );
}
