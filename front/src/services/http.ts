import axios, {
  type AxiosRequestConfig,
  type AxiosResponse,
  type RawAxiosResponseHeaders,
  type AxiosResponseHeaders,
} from "axios";
import { useAuthStore } from "../store/authStore.ts";
import {
  recoverManagerAccess,
  restoreManagerSession,
  revokeManagerSession,
} from "./authRuntime.ts";
import {
  applyManagerAuthBrowserHeaders,
  createHttpAuthRefreshHandler,
  createProtectedManagerRequestRecovery,
  createProtectedManagerRequestGate,
  type HttpAuthRefreshDependencies,
  type HttpAuthRefreshError,
  type RetriableHttpRequest,
} from "./httpAuthRefresh.ts";
import { getAccessToken } from "./authTokens.ts";
import { performanceCollector, registerPerformanceUploader } from "./performance.ts";
import type { ClientPerformanceReceipt, PerformanceHttpAttempt } from "./performanceState.ts";

declare module "axios" {
  interface AxiosRequestConfig {
    _cyderPerformanceParent?: string;
    _cyderPerformanceAttempt?: PerformanceHttpAttempt;
  }
}
import {
  accountRequestSignal,
  assertAccountGeneration,
  currentAccountGeneration,
  currentAccountSubject,
} from "./accountScope.ts";

const apiClient = axios.create({
  headers: {
    "Content-Type": "application/json",
  },
});

const PRESERVE_RAW_RESPONSE = "_cyderPreserveRawResponse";

interface RawManagerHttpRequestConfig extends AxiosRequestConfig {
  _cyderPreserveRawResponse: true;
}

export interface RawManagerHttpResponse<T> {
  data: T;
  status: number;
  statusText: string;
  headers: RawAxiosResponseHeaders | AxiosResponseHeaders;
}

const authHttpDependencies = {
  getAccessToken,
  getLifecycle: () => useAuthStore().lifecycle,
  getRole: () => useAuthStore().subject?.role ?? null,
  getEnabled: () => useAuthStore().subject?.is_enabled ?? null,
  restoreSession: restoreManagerSession,
  recoverAccess: recoverManagerAccess,
  revokeSession: revokeManagerSession,
  retryRequest: (originalRequest: RetriableHttpRequest) => {
    assertAccountGeneration(originalRequest._accountGeneration ?? -1);
    return apiClient(originalRequest);
  },
} satisfies HttpAuthRefreshDependencies;

export const gateProtectedManagerRequest = createProtectedManagerRequestGate(
  authHttpDependencies,
);
export const recoverProtectedManagerRequest =
  createProtectedManagerRequestRecovery(authHttpDependencies);
const handleAuthRefresh = createHttpAuthRefreshHandler(
  authHttpDependencies,
  recoverProtectedManagerRequest,
);

apiClient.interceptors.request.use(
  async (config) => {
    const request = config as unknown as RetriableHttpRequest;
    const existingGeneration = request._accountGeneration;
    const startedGeneration = currentAccountGeneration();
    const hadSubject = currentAccountSubject() !== null;
    if (existingGeneration !== undefined) assertAccountGeneration(existingGeneration);
    config.signal = accountRequestSignal(config.signal as AbortSignal | undefined);
    request.signal = config.signal as AbortSignal;
    applyManagerAuthBrowserHeaders(request);
    await gateProtectedManagerRequest(request);
    if (existingGeneration !== undefined) assertAccountGeneration(existingGeneration);
    else if (hadSubject) assertAccountGeneration(startedGeneration);
    request._accountGeneration = currentAccountGeneration();
    config._cyderPerformanceAttempt = performanceCollector.beginHttp(config.url, config._cyderPerformanceParent);
    if (config._cyderPerformanceAttempt) config._cyderPerformanceParent = config._cyderPerformanceAttempt.parent;
    return config;
  },
  (error) => Promise.reject(error),
);

apiClient.interceptors.response.use(
  (response) => {
    performanceCollector.finishHttp(response.config._cyderPerformanceAttempt ?? null, response.status,
      response.headers["x-cyder-performance-id"]);
    response.config._cyderPerformanceAttempt = null;
    assertAccountGeneration((response.config as unknown as RetriableHttpRequest)._accountGeneration ?? -1);
    if (
      (response.config as RawManagerHttpRequestConfig)[PRESERVE_RAW_RESPONSE]
    ) {
      return response;
    }
    if (
      response.config.responseType &&
      response.config.responseType !== "json"
    ) {
      return response.data;
    }
    if (
      response.data &&
      typeof response.data === "object" &&
      "data" in response.data
    ) {
      return response.data.data;
    }
    return response.data;
  },
  (error) => {
    const failed = error as { config?: AxiosRequestConfig; code?: string;
      response?: { status?: number; headers?: Record<string, unknown> } };
    performanceCollector.finishHttp(failed.config?._cyderPerformanceAttempt ?? null,
      failed.response?.status, failed.response?.headers?.["x-cyder-performance-id"], failed.code === "ERR_CANCELED",
      failed.code === "ECONNABORTED" || failed.code === "ETIMEDOUT");
    if (failed.config) failed.config._cyderPerformanceAttempt = null;
    const generation = (error as HttpAuthRefreshError).config?._accountGeneration;
    if (generation !== undefined) assertAccountGeneration(generation);
    return handleAuthRefresh(error as HttpAuthRefreshError).then((result) => {
      if (generation !== undefined) assertAccountGeneration(generation);
      return result;
    });
  },
);

export const request = apiClient;
registerPerformanceUploader((batch, signal) => apiClient.post<ClientPerformanceReceipt, ClientPerformanceReceipt>(
  "/api/me/performance-events", batch, { signal, _skipAuthRetry: true } as AxiosRequestConfig,
));

export function getRawManagerResponse<T>(
  url: string,
  config: Omit<AxiosRequestConfig, "url" | "method"> = {},
): Promise<RawManagerHttpResponse<T>> {
  const rawConfig: RawManagerHttpRequestConfig = {
    ...config,
    _cyderPreserveRawResponse: true,
  };
  return apiClient.get<T, AxiosResponse<T>>(url, rawConfig);
}

export function postRawManagerResponse<T>(
  url: string,
  data?: unknown,
  config: Omit<AxiosRequestConfig, "url" | "method" | "data"> = {},
): Promise<RawManagerHttpResponse<T>> {
  const rawConfig: RawManagerHttpRequestConfig = {
    ...config,
    _cyderPreserveRawResponse: true,
  };
  return apiClient.post<T, AxiosResponse<T>>(url, data, rawConfig);
}
