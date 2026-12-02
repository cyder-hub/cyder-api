import type { AxiosRequestConfig } from "axios";
import { request } from "./http";
import type {
  PolicyDraft,
  SelfSensitiveContentView,
  SensitivePreview,
} from "./types/selfSensitiveContent";

const BASE = "/api/me/sensitive-content";
const noReplay: AxiosRequestConfig & { _skipAuthRetry: boolean } = {
  _skipAuthRetry: true,
  headers: { "X-Cyder-Auth": "1" },
};
export function getSelfSensitiveContent(
  signal?: AbortSignal,
): Promise<SelfSensitiveContentView> {
  return request.get(BASE, { signal });
}
export function saveSelfSensitiveContent(
  expected_revision: number,
  draft_policy: PolicyDraft,
  signal?: AbortSignal,
): Promise<SelfSensitiveContentView> {
  return request.put(
    BASE,
    { expected_revision, draft_policy },
    { ...noReplay, signal },
  );
}
export function previewSelfSensitiveContent(
  text: string,
  draft_policy: PolicyDraft,
  provider_id: number | null,
  signal?: AbortSignal,
): Promise<SensitivePreview> {
  return request.post(
    `${BASE}/preview`,
    { text, draft_policy, provider_id },
    { ...noReplay, signal },
  );
}
