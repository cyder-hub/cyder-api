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
  restoreSession: restoreManagerSession,
  recoverAccess: recoverManagerAccess,
  revokeSession: revokeManagerSession,
  retryRequest: (originalRequest: RetriableHttpRequest) =>
    apiClient(originalRequest),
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
    applyManagerAuthBrowserHeaders(request);
    await gateProtectedManagerRequest(request);
    return config;
  },
  (error) => Promise.reject(error),
);

apiClient.interceptors.response.use(
  (response) => {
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
  (error) => handleAuthRefresh(error as HttpAuthRefreshError),
);

export const request = apiClient;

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
