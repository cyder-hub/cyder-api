import { authErrorCode } from "./authErrors.ts";
import { waitForAccountVerification } from "./accountScope.ts";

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
  _accountGeneration?: number;
  headers?: MutableHeaders;
  method?: string;
  url?: string;
  signal?: AbortSignal;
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
  getRole?: () => "admin" | "manager" | "user" | null;
  getEnabled?: () => boolean | null;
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

export class ManagerAuthorizationRequiredError extends Error {
  constructor() {
    super("administrator access is required");
    this.name = "ManagerAuthorizationRequiredError";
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
  "/api/auth/bootstrap/status",
  "/api/auth/bootstrap",
  "/api/auth/login/password",
  "/api/auth/login/totp",
  "/api/auth/recovery/start",
  "/api/auth/recovery/confirm",
  "/api/auth/access",
  "/api/auth/logout",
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
    (request.url ?? "").startsWith("/api/")
  );
}

export function applyManagerAuthBrowserHeaders(
  request: RetriableHttpRequest,
): void {
  if (!isManagerAuthPost(request)) return;
  setRequestHeader(request, "Content-Type", "application/json");
  setRequestHeader(request, "X-Cyder-Auth", "1");
}

function isProtectedManagerRequest(request: RetriableHttpRequest): boolean {
  return (
    ((request.url ?? "").startsWith("/api/admin/") ||
      (request.url ?? "").startsWith("/api/me") ||
      (request.url ?? "").startsWith("/api/auth/")) &&
    !isPublicManagerAuthRequest(request)
  );
}

export function createProtectedManagerRequestGate(
  deps: Pick<
    HttpAuthRefreshDependencies,
    "getAccessToken" | "getLifecycle" | "getRole" | "getEnabled" | "restoreSession"
  >,
) {
  return async function gateProtectedManagerRequest(
    request: RetriableHttpRequest,
  ): Promise<RetriableHttpRequest> {
    if (!isProtectedManagerRequest(request)) return request;

    await waitForAccountVerification(request.signal);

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
    if (deps.getEnabled?.() === false) throw new ManagerAuthorizationRequiredError();
    if ((request.url ?? "").startsWith("/api/admin/") && deps.getRole?.() === "user") {
      throw new ManagerAuthorizationRequiredError();
    }
    if (deps.getRole?.() === "manager") {
      const url = (request.url ?? "").split("?")[0]!;
      const accountApi = /^\/api\/admin\/user(?:\/|$)/.test(url);
      const groupMembership = /^\/api\/admin\/user\/[1-9]\d*\/groups$/.test(url)
        && ["get", "put"].includes((request.method ?? "get").toLowerCase());
      const diagnosticWrite = url === "/api/admin/model-diagnostics/settings"
        && !["get", "head"].includes((request.method ?? "get").toLowerCase());
      const notificationSettings = /^\/api\/admin\/operations\/settings(?:\/|$)/.test(url);
      if ((accountApi && !groupMembership) || url === "/api/admin/user-key-policy" || diagnosticWrite || notificationSettings) {
        throw new ManagerAuthorizationRequiredError();
      }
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
    await hydrateBoundedManagerError(error);

    if (
      error.response?.status !== 401 ||
      !originalRequest ||
      originalRequest._retry ||
      originalRequest._skipAuthRetry ||
      !isProtectedManagerRequest(originalRequest)
    ) {
      throw error;
    }

    originalRequest._retry = true;
    try {
      const token = await sharedRecovery();
      setAuthorizationHeader(originalRequest, token);
      return token;
    } catch (recoveryError) {
      if ([1401, 1402, 1410].includes(authErrorCode(recoveryError) ?? -1)) {
        invalidateSession();
      }
      throw recoveryError;
    }
  };
}
