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
} from "./types";

export function getProviderDetailList(): Promise<ProviderListItem[]> {
  return request("/api/admin/provider/detail/list");
}

export function getProviderSummaryList(): Promise<ProviderSummaryItem[]> {
  return request.get("/api/admin/provider/summary/list");
}

export function getChannelDefinitions(): Promise<ChannelDefinition[]> {
  return request.get("/api/admin/provider/channel-definitions");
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
): Promise<ProviderListItem> {
  return request.get(`/api/admin/provider/${id}/detail`);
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

export function getProviderCredentials(id: number | string): Promise<ProviderCredentialSummary[]> {
  return request.get(`/api/admin/provider/${id}/credentials`);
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
