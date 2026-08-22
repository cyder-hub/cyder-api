import { authErrorCode } from "./authErrors.ts";

export type AuthLifecycle =
  | "unknown"
  | "restoring"
  | "authenticated"
  | "anonymous";

type MutableHeaders = Record<string, string> & {
  set?: (name: string, value: string) => void;
};

export interface RetriableHttpRequest {
  _retry?: boolean;
  _skipAuthRetry?: boolean;
  headers?: MutableHeaders;
  method?: string;
  url?: string;
  [key: string]: unknown;
}

export interface HttpAuthRefreshError {
  config?: RetriableHttpRequest;
  response?: {
    status?: number;
    data?: unknown;
    headers?:
      | Record<string, unknown>
      | { get?: (name: string) => unknown };
  };
}

export interface HttpAuthRefreshDependencies {
  getAccessToken: () => string | null;
  getLifecycle: () => AuthLifecycle;
  restoreSession: () => Promise<boolean>;
  recoverAccess: () => Promise<string>;
  revokeSession: () => void;
  retryRequest: (request: RetriableHttpRequest) => Promise<unknown>;
}

export class ManagerAuthenticationRequiredError extends Error {
  constructor() {
    super("manager authentication is required");
    this.name = "ManagerAuthenticationRequiredError";
  }
}

export const MAX_BINARY_MANAGER_ERROR_BYTES = 64 * 1024;

export interface ManagerHttpErrorEnvelope {
  code: number;
  msg: string;
}

function responseHeader(error: HttpAuthRefreshError, name: string): string {
  const headers = error.response?.headers;
  if (!headers) return "";
  if ("get" in headers && typeof headers.get === "function") {
    const value = headers.get(name);
    return typeof value === "string" ? value : "";
  }
  const entry = Object.entries(headers).find(
    ([key]) => key.toLowerCase() === name.toLowerCase(),
  );
  return typeof entry?.[1] === "string" ? entry[1] : "";
}

function isJsonMediaType(value: string): boolean {
  const mediaType = value.split(";", 1)[0]?.trim().toLowerCase() ?? "";
  return mediaType === "application/json" || mediaType.endsWith("+json");
}

async function boundedBinaryBytes(data: unknown): Promise<Uint8Array | null> {
  if (data instanceof ArrayBuffer) {
    if (data.byteLength > MAX_BINARY_MANAGER_ERROR_BYTES) return null;
    return new Uint8Array(data);
  }
  if (ArrayBuffer.isView(data)) {
    if (data.byteLength > MAX_BINARY_MANAGER_ERROR_BYTES) return null;
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  if (typeof Blob !== "undefined" && data instanceof Blob) {
    if (data.size > MAX_BINARY_MANAGER_ERROR_BYTES) return null;
    try {
      return new Uint8Array(await data.arrayBuffer());
    } catch {
      return null;
    }
  }
  return null;
}

function parseManagerErrorEnvelope(bytes: Uint8Array): ManagerHttpErrorEnvelope | null {
  try {
    const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    const value: unknown = JSON.parse(decoded);
    if (!value || typeof value !== "object" || Array.isArray(value)) return null;
    const fields = Object.keys(value);
    if (
      fields.length !== 2 ||
      !fields.includes("code") ||
      !fields.includes("msg")
    ) {
      return null;
    }
    const envelope = value as { code?: unknown; msg?: unknown };
    if (!Number.isInteger(envelope.code) || typeof envelope.msg !== "string") {
      return null;
    }
    return { code: envelope.code as number, msg: envelope.msg };
  } catch {
    return null;
  }
}

export async function hydrateBoundedManagerError(
  error: HttpAuthRefreshError,
): Promise<ManagerHttpErrorEnvelope | null> {
  const data = error.response?.data;
  if (
    data &&
    typeof data === "object" &&
    !ArrayBuffer.isView(data) &&
    !(data instanceof ArrayBuffer) &&
    !(typeof Blob !== "undefined" && data instanceof Blob)
  ) {
    const envelope = data as { code?: unknown; msg?: unknown };
    return Number.isInteger(envelope.code) && typeof envelope.msg === "string"
      ? { code: envelope.code as number, msg: envelope.msg }
      : null;
  }
  const blobType =
    typeof Blob !== "undefined" && data instanceof Blob ? data.type : "";
  if (!isJsonMediaType(responseHeader(error, "content-type") || blobType)) {
    return null;
  }
  const bytes = await boundedBinaryBytes(data);
  if (!bytes) return null;
  const envelope = parseManagerErrorEnvelope(bytes);
  if (envelope && error.response) error.response.data = envelope;
  return envelope;
}

function setRequestHeader(
  request: RetriableHttpRequest,
  name: string,
  value: string,
): void {
  request.headers ??= {};
  if (typeof request.headers.set === "function") {
    request.headers.set(name, value);
  } else {
    request.headers[name] = value;
  }
}

function setAuthorizationHeader(
  request: RetriableHttpRequest,
  token: string,
): void {
  setRequestHeader(request, "Authorization", `Bearer ${token}`);
}

const PUBLIC_MANAGER_AUTH_PATHS = [
  "/ai/manager/api/auth/bootstrap/status",
  "/ai/manager/api/auth/bootstrap",
  "/ai/manager/api/auth/login/password",
  "/ai/manager/api/auth/login/totp",
  "/ai/manager/api/auth/recovery/start",
  "/ai/manager/api/auth/recovery/confirm",
  "/ai/manager/api/auth/access",
  "/ai/manager/api/auth/logout",
];

export function isPublicManagerAuthRequest(
  request: RetriableHttpRequest,
): boolean {
  const url = request.url ?? "";
  return PUBLIC_MANAGER_AUTH_PATHS.some(
    (path) => url === path || url.startsWith(`${path}?`),
  );
}

function isManagerAuthPost(request: RetriableHttpRequest): boolean {
  return (
    (request.method ?? "get").toLowerCase() === "post" &&
    (request.url ?? "").startsWith("/ai/manager/api/auth/")
  );
}

export function applyManagerAuthBrowserHeaders(
  request: RetriableHttpRequest,
): void {
  if (!isManagerAuthPost(request)) return;
  setRequestHeader(request, "Content-Type", "application/json");
  setRequestHeader(request, "X-Cyder-Manager-Auth", "1");
}

function isProtectedManagerRequest(request: RetriableHttpRequest): boolean {
  return (
    (request.url ?? "").startsWith("/ai/manager/api/") &&
    !isPublicManagerAuthRequest(request)
  );
}

export function createProtectedManagerRequestGate(
  deps: Pick<
    HttpAuthRefreshDependencies,
    "getAccessToken" | "getLifecycle" | "restoreSession"
  >,
) {
  return async function gateProtectedManagerRequest(
    request: RetriableHttpRequest,
  ): Promise<RetriableHttpRequest> {
    if (!isProtectedManagerRequest(request)) return request;

    const lifecycle = deps.getLifecycle();
    if (
      (lifecycle === "unknown" || lifecycle === "restoring") &&
      !(await deps.restoreSession())
    ) {
      throw new ManagerAuthenticationRequiredError();
    }
    if (deps.getLifecycle() === "anonymous") {
      throw new ManagerAuthenticationRequiredError();
    }

    const token = deps.getAccessToken();
    if (!token) throw new ManagerAuthenticationRequiredError();
    setAuthorizationHeader(request, token);
    return request;
  };
}

export function createHttpAuthRefreshHandler(
  deps: HttpAuthRefreshDependencies,
  recoverProtectedRequest = createProtectedManagerRequestRecovery(deps),
) {
  return async function handleHttpAuthRefresh(
    error: HttpAuthRefreshError,
  ): Promise<unknown> {
    const originalRequest = error.config;
    await recoverProtectedRequest(error);
    return deps.retryRequest(originalRequest!);
  };
}

export type ProtectedManagerRequestRecovery = (
  error: HttpAuthRefreshError,
) => Promise<string>;

export function createProtectedManagerRequestRecovery(
  deps: Pick<
    HttpAuthRefreshDependencies,
    "recoverAccess" | "revokeSession"
  >,
): ProtectedManagerRequestRecovery {
  let recoveryPromise: Promise<string> | null = null;

  const invalidateSession = (): void => {
    deps.revokeSession();
  };

  const sharedRecovery = (): Promise<string> => {
    if (recoveryPromise) return recoveryPromise;
    recoveryPromise = deps.recoverAccess().finally(() => {
      recoveryPromise = null;
    });
    return recoveryPromise;
  };

  return async function recoverProtectedManagerRequest(
    error: HttpAuthRefreshError,
  ): Promise<string> {
    const originalRequest = error.config;
    const decodedError = await hydrateBoundedManagerError(error);
    const code = decodedError?.code ?? authErrorCode(error);

    if (
      error.response?.status !== 401 ||
      !originalRequest ||
      originalRequest._retry ||
      originalRequest._skipAuthRetry ||
      isPublicManagerAuthRequest(originalRequest)
    ) {
      throw error;
    }

    if (![1432, 1433, 1435].includes(code ?? -1)) throw error;

    originalRequest._retry = true;
    try {
      const token = await sharedRecovery();
      setAuthorizationHeader(originalRequest, token);
      return token;
    } catch (recoveryError) {
      if ([1441, 1444].includes(authErrorCode(recoveryError) ?? -1)) {
        invalidateSession();
      }
      throw recoveryError;
    }
  };
}
