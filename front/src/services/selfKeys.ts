import type { AxiosRequestConfig } from "axios";
import { request } from "./http";
import type { SelfKeyCreate, SelfKeyIssued, SelfKeyPage } from "./types/selfKeys";

const BASE = "/api/me/keys";
// Credential mutations must be resolved by re-reading the list after any
// uncertain response. The HTTP auth layer must never replay these commands.
const noCredentialReplay: AxiosRequestConfig & { _skipAuthRetry: boolean } = { _skipAuthRetry: true };

export function listSelfKeys(limit = 20, offset = 0, signal?: AbortSignal): Promise<SelfKeyPage> {
  return request.get(BASE, { params: { limit, offset }, signal });
}

export function createSelfKey(payload: SelfKeyCreate): Promise<SelfKeyIssued> {
  return request.post(BASE, payload, noCredentialReplay);
}

export function rotateSelfKey(id: number, revision: number): Promise<SelfKeyIssued> {
  return request.post(`${BASE}/${id}/rotate`, { expected_revision: revision }, noCredentialReplay);
}

export function revokeSelfKey(id: number, revision: number): Promise<void> {
  return request.post(`${BASE}/${id}/revoke`, { expected_revision: revision }, noCredentialReplay);
}
