import axios, { type AxiosRequestConfig } from "axios";

import {
  postRawManagerResponse,
  request,
  type RawManagerHttpResponse,
} from "./http.ts";
import {
  runWithSecretGovernanceReauth,
} from "./managerReauth.ts";
import { parsePortableConfigExportFilename } from "./portableConfigDownload.ts";
import type {
  PortableConfigApplyExpected,
  PortableConfigApplyResponse,
  PortableConfigExportDownload,
  PortableConfigInspectResponse,
  PortableConfigManagerError,
  PortableConfigPreviewResponse,
  PortableConfigStatus,
} from "./types/portableConfig.ts";

export const PORTABLE_CONFIG_BASE = "/ai/manager/api/portable-config";
export const PORTABLE_CONFIG_MIME = "application/vnd.cyder.portable-config";

export const PORTABLE_CONFIG_ERROR_CODES = {
  PACKAGE_TOO_LARGE: 1541,
  INVALID_MAGIC: 1542,
  INVALID_METADATA: 1543,
  UNSUPPORTED_VERSION: 1544,
  UNSUPPORTED_CRYPTO: 1545,
  INVALID_LENGTH: 1546,
  DIGEST_MISMATCH: 1547,
  CRYPTO_BUSY: 1548,
  NOTHING_TO_EXPORT: 1549,
  AUTHENTICATION_FAILED: 1550,
  MANIFEST_INVALID: 1551,
  DEPENDENCY_INVALID: 1552,
  DOMAIN_INVALID: 1553,
  TARGET_NOT_EMPTY: 1554,
  PREVIEW_MISMATCH: 1555,
  TARGET_CHANGED: 1556,
  APPLY_CONFLICT: 1557,
  OPERATION_UNAVAILABLE: 1558,
  RESTART_REQUIRED: 1559,
  SECRET_UNAVAILABLE: 1560,
  INVALID_REQUEST: 1561,
  SEMANTIC_UNSUPPORTED: 1562,
} as const;

export class PortableConfigPassphraseError extends Error {
  readonly reason: "tooShort" | "tooLong";

  constructor(reason: "tooShort" | "tooLong") {
    super("portable config passphrase does not satisfy the length policy");
    this.name = "PortableConfigPassphraseError";
    this.reason = reason;
  }
}

export function normalizePortableConfigPassphrase(value: string): string {
  const normalized = value.normalize("NFC");
  const codePoints = Array.from(normalized).length;
  if (codePoints < 15) throw new PortableConfigPassphraseError("tooShort");
  if (codePoints > 128) throw new PortableConfigPassphraseError("tooLong");
  return normalized;
}

export class PortableConfigRequestError extends Error {
  readonly code: number;
  readonly status: number | null;
  readonly serverMessage: string;
  readonly details: PortableConfigManagerError["details"];

  constructor(
    error: PortableConfigManagerError,
    status: number | null = null,
  ) {
    super("portable config request failed");
    this.name = "PortableConfigRequestError";
    this.code = error.code;
    this.status = status;
    this.serverMessage = error.msg;
    this.details = error.details;
  }
}

export function isPortableConfigRequestError(
  error: unknown,
): error is PortableConfigRequestError {
  return error instanceof PortableConfigRequestError;
}

type PortableConfigHttpConfig = Pick<
  AxiosRequestConfig,
  "headers" | "signal" | "responseType"
>;

export interface PortableConfigHttpClient {
  get<T>(url: string, config?: PortableConfigHttpConfig): Promise<T>;
  post<T>(
    url: string,
    data?: unknown,
    config?: PortableConfigHttpConfig,
  ): Promise<T>;
  postRaw<T>(
    url: string,
    data?: unknown,
    config?: PortableConfigHttpConfig,
  ): Promise<RawManagerHttpResponse<T>>;
}

export type PortableConfigReauthRunner = <T>(
  action: () => Promise<T>,
) => Promise<T>;

export interface PortableConfigServiceDependencies {
  client?: PortableConfigHttpClient;
  reauth?: PortableConfigReauthRunner;
}

const defaultClient: PortableConfigHttpClient = {
  get<T>(url: string, config?: PortableConfigHttpConfig): Promise<T> {
    // The shared response interceptor unwraps Manager envelopes to their data.
    return request.get<T, unknown>(url, config) as Promise<T>;
  },
  post<T>(url: string, data?: unknown, config?: PortableConfigHttpConfig): Promise<T> {
    return request.post<T, unknown>(url, data, config) as Promise<T>;
  },
  postRaw<T>(
    url: string,
    data?: unknown,
    config?: PortableConfigHttpConfig,
  ): Promise<RawManagerHttpResponse<T>> {
    return postRawManagerResponse(url, data, config);
  },
};

const defaultDependencies: Required<PortableConfigServiceDependencies> = {
  client: defaultClient,
  reauth: runWithSecretGovernanceReauth,
};

const MAX_ERROR_BODY_BYTES = 64 * 1024;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function parseTargetDetails(value: unknown) {
  if (!isRecord(value)) return undefined;
  const keys = Object.keys(value).sort();
  const expected = [
    "cost_configuration",
    "logical_model",
    "physical_model",
    "provider_connectivity",
    "request_patch",
  ];
  if (keys.length !== expected.length || !keys.every((key, i) => key === expected[i])) {
    return undefined;
  }
  if (
    !expected.every(
      (key) =>
        typeof value[key] === "number" &&
        Number.isSafeInteger(value[key]) &&
        value[key] >= 0,
    )
  ) {
    return undefined;
  }
  return value as unknown as PortableConfigManagerError["details"];
}

function parseManagerError(value: unknown): PortableConfigManagerError | null {
  if (!isRecord(value)) return null;
  if (
    typeof value.code !== "number" ||
    !Number.isInteger(value.code) ||
    typeof value.msg !== "string"
  ) {
    return null;
  }
  return {
    code: value.code,
    msg: value.msg,
    details: parseTargetDetails(value.details),
  };
}

async function decodeErrorPayload(value: unknown): Promise<unknown> {
  if (typeof value === "string") return value;
  if (value instanceof ArrayBuffer) {
    if (value.byteLength > MAX_ERROR_BODY_BYTES) return null;
    return new TextDecoder("utf-8", { fatal: true }).decode(value);
  }
  if (ArrayBuffer.isView(value)) {
    if (value.byteLength > MAX_ERROR_BODY_BYTES) return null;
    return new TextDecoder("utf-8", { fatal: true }).decode(value);
  }
  if (typeof Blob !== "undefined" && value instanceof Blob) {
    if (value.size > MAX_ERROR_BODY_BYTES) return null;
    return value.text();
  }
  return value;
}

export async function toPortableConfigRequestError(
  error: unknown,
): Promise<PortableConfigRequestError | null> {
  if (isPortableConfigRequestError(error)) return error;
  if (!axios.isAxiosError(error) || !error.response) return null;

  const decoded = await decodeErrorPayload(error.response.data);
  let payload: unknown = decoded;
  if (typeof decoded === "string") {
    try {
      payload = JSON.parse(decoded);
    } catch {
      return null;
    }
  }
  const managerError = parseManagerError(payload);
  return managerError
    ? new PortableConfigRequestError(managerError, error.response.status)
    : null;
}

async function callPortableConfig<T>(operation: () => Promise<T>): Promise<T> {
  try {
    return await operation();
  } catch (error) {
    const normalized = await toPortableConfigRequestError(error);
    if (normalized) throw normalized;
    throw error;
  }
}

function appendFile(form: FormData, file: File): void {
  // Never forward the operator's local filename to the manager API.
  form.append("file", file, "portable-config.cyderpc");
}

function appendText(form: FormData, name: string, value: string): void {
  form.append(name, value);
}

function multipartRequestConfig(signal?: AbortSignal): PortableConfigHttpConfig {
  return {
    signal,
    // The shared client defaults to application/json. `null` removes that
    // inherited header so the browser can add multipart/form-data with its
    // generated boundary for this FormData body.
    headers: { "Content-Type": null },
  };
}

export function buildPortableConfigInspectForm(file: File): FormData {
  const form = new FormData();
  appendFile(form, file);
  return form;
}

export function buildPortableConfigPreviewForm(
  file: File,
  passphrase: string,
): FormData {
  const form = new FormData();
  appendFile(form, file);
  appendText(form, "passphrase", normalizePortableConfigPassphrase(passphrase));
  return form;
}

export function buildPortableConfigApplyForm(
  file: File,
  passphrase: string,
  expected: PortableConfigApplyExpected,
): FormData {
  const form = new FormData();
  appendFile(form, file);
  appendText(form, "passphrase", normalizePortableConfigPassphrase(passphrase));
  appendText(form, "preview_contract_version", String(expected.preview_contract_version));
  appendText(form, "manifest_id", expected.manifest_id);
  appendText(form, "package_digest", expected.package_digest);
  appendText(form, "plan_fingerprint", expected.plan_fingerprint);
  return form;
}

function responseHeader(headers: unknown, name: string): string {
  const headerBag = headers as {
    get?: (headerName: string) => unknown;
    [key: string]: unknown;
  };
  if (typeof headerBag?.get === "function") {
    const value = headerBag.get(name);
    return typeof value === "string" ? value : "";
  }
  const entry = Object.entries(headerBag ?? {}).find(
    ([key]) => key.toLowerCase() === name.toLowerCase(),
  );
  return typeof entry?.[1] === "string" ? entry[1] : "";
}

function parseCountHeader(value: string): number | null {
  if (!/^[0-9]+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : null;
}

export interface PortableConfigService {
  inspect(file: File, signal?: AbortSignal): Promise<PortableConfigInspectResponse>;
  exportConfig(
    passphrase: string,
    signal?: AbortSignal,
  ): Promise<PortableConfigExportDownload>;
  getStatus(signal?: AbortSignal): Promise<PortableConfigStatus>;
  preview(
    file: File,
    passphrase: string,
    signal?: AbortSignal,
  ): Promise<PortableConfigPreviewResponse>;
  apply(
    file: File,
    passphrase: string,
    expected: PortableConfigApplyExpected,
    signal?: AbortSignal,
  ): Promise<PortableConfigApplyResponse>;
}

export function createPortableConfigService(
  dependencies: PortableConfigServiceDependencies = {},
): PortableConfigService {
  const client = dependencies.client ?? defaultDependencies.client;
  const reauth = dependencies.reauth ?? defaultDependencies.reauth;

  return {
    inspect(file, signal) {
      return callPortableConfig(() =>
        client.post<PortableConfigInspectResponse>(
          `${PORTABLE_CONFIG_BASE}/inspect`,
          buildPortableConfigInspectForm(file),
          multipartRequestConfig(signal),
        ),
      );
    },

    exportConfig(passphrase, signal) {
      return callPortableConfig(() =>
        reauth(async () => {
          const response = await client.postRaw<Blob>(
            `${PORTABLE_CONFIG_BASE}/export`,
            { passphrase: normalizePortableConfigPassphrase(passphrase) },
            { responseType: "blob", signal },
          );
          return {
            blob: response.data,
            filename: parsePortableConfigExportFilename(
              responseHeader(response.headers, "content-disposition"),
            ),
            content_type:
              responseHeader(response.headers, "content-type") ||
              PORTABLE_CONFIG_MIME,
            content_length: parseCountHeader(
              responseHeader(response.headers, "content-length"),
            ),
            exported_keys: parseCountHeader(
              responseHeader(
                response.headers,
                "x-cyder-portable-config-exported-keys",
              ),
            ),
            skipped_disabled_keys: parseCountHeader(
              responseHeader(
                response.headers,
                "x-cyder-portable-config-skipped-disabled-keys",
              ),
            ),
            skipped_deleted_keys: parseCountHeader(
              responseHeader(
                response.headers,
                "x-cyder-portable-config-skipped-deleted-keys",
              ),
            ),
            skipped_expired_keys: parseCountHeader(
              responseHeader(
                response.headers,
                "x-cyder-portable-config-skipped-expired-keys",
              ),
            ),
            skipped_invalid_credential_keys: parseCountHeader(
              responseHeader(
                response.headers,
                "x-cyder-portable-config-skipped-invalid-credential-keys",
              ),
            ),
          };
        }),
      );
    },

    getStatus(signal) {
      return callPortableConfig(() =>
        client.get<PortableConfigStatus>(
          `${PORTABLE_CONFIG_BASE}/status`,
          { signal },
        ),
      );
    },

    preview(file, passphrase, signal) {
      return callPortableConfig(() =>
        reauth(() =>
          client.post<PortableConfigPreviewResponse>(
            `${PORTABLE_CONFIG_BASE}/import/preview`,
            buildPortableConfigPreviewForm(file, passphrase),
            multipartRequestConfig(signal),
          ),
        ),
      );
    },

    apply(file, passphrase, expected, signal) {
      return callPortableConfig(() =>
        reauth(() =>
          client.post<PortableConfigApplyResponse>(
            `${PORTABLE_CONFIG_BASE}/import/apply`,
            buildPortableConfigApplyForm(file, passphrase, expected),
            multipartRequestConfig(signal),
          ),
        ),
      );
    },
  };
}

export const portableConfigService = createPortableConfigService();

export const inspectPortableConfig = (file: File, signal?: AbortSignal) =>
  portableConfigService.inspect(file, signal);
export const exportPortableConfig = (passphrase: string, signal?: AbortSignal) =>
  portableConfigService.exportConfig(passphrase, signal);
export const getPortableConfigStatus = (signal?: AbortSignal) =>
  portableConfigService.getStatus(signal);
export const previewPortableConfig = (
  file: File,
  passphrase: string,
  signal?: AbortSignal,
) => portableConfigService.preview(file, passphrase, signal);
export const applyPortableConfig = (
  file: File,
  passphrase: string,
  expected: PortableConfigApplyExpected,
  signal?: AbortSignal,
) => portableConfigService.apply(file, passphrase, expected, signal);
