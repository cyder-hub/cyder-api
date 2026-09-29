import {
  MAX_BINARY_MANAGER_ERROR_BYTES,
  hydrateBoundedManagerError,
  type HttpAuthRefreshError,
  type ProtectedManagerRequestRecovery,
  type RetriableHttpRequest,
} from "./httpAuthRefresh.ts";
import type { RequestArtifactPathKind } from "./types";
import { accountRequestSignal, assertAccountGeneration, currentAccountGeneration } from "./accountScope.ts";

export const MAX_ARTIFACT_TRANSFER_CHUNK_BYTES = 64 * 1024;

export type ManagerArtifactTransportErrorKind =
  | "invalid-request"
  | "network"
  | "preflight"
  | "post-header"
  | "size-mismatch"
  | "consumer"
  | "cancelled";

export class ManagerArtifactTransportError extends Error {
  readonly kind: ManagerArtifactTransportErrorKind;
  readonly status: number | null;
  readonly code: number | null;
  readonly serverMessage: string | null;
  readonly metadataRefreshRequired: boolean;
  readonly applicationBytesRead: number | null;
  readonly expectedApplicationBytes: number | null;

  constructor(
    kind: ManagerArtifactTransportErrorKind,
    options: {
      cause?: unknown;
      status?: number | null;
      code?: number | null;
      serverMessage?: string | null;
      metadataRefreshRequired?: boolean;
      applicationBytesRead?: number | null;
      expectedApplicationBytes?: number | null;
    } = {},
  ) {
    super(`request Artifact transport failed: ${kind}`, {
      cause: options.cause,
    });
    this.name = "ManagerArtifactTransportError";
    this.kind = kind;
    this.status = options.status ?? null;
    this.code = options.code ?? null;
    this.serverMessage = options.serverMessage ?? null;
    this.metadataRefreshRequired =
      options.metadataRefreshRequired ?? false;
    this.applicationBytesRead = options.applicationBytesRead ?? null;
    this.expectedApplicationBytes = options.expectedApplicationBytes ?? null;
  }
}

export interface ManagerArtifactResponseHeaders {
  contentType: string;
  httpContentEncoding: string | null;
  contentDisposition: string;
}

export interface ManagerArtifactReadProgress {
  applicationBytesRead: number;
  expectedApplicationBytes: number;
}

export type ManagerArtifactChunkDecision =
  | { type: "continue" }
  | { type: "stop"; reason: string }
  | void;

export type ManagerArtifactChunkHandler = (
  chunk: ArrayBuffer,
  progress: ManagerArtifactReadProgress,
) => ManagerArtifactChunkDecision | Promise<ManagerArtifactChunkDecision>;

interface ManagerArtifactReadResultBase extends ManagerArtifactReadProgress {
  readVerified: boolean;
  metadataRefreshRequired: boolean;
  headers: ManagerArtifactResponseHeaders;
}

export type ManagerArtifactReadResult =
  | (ManagerArtifactReadResultBase & {
      completion: "verified";
      readVerified: true;
      metadataRefreshRequired: true;
    })
  | (ManagerArtifactReadResultBase & {
      completion: "controlled-stop";
      readVerified: false;
      metadataRefreshRequired: false;
      stopReason: string;
    })
  | (ManagerArtifactReadResultBase & {
      completion: "cancelled";
      readVerified: false;
      metadataRefreshRequired: false;
    });

export interface ReadManagerArtifactOptions {
  requestId: string;
  artifactKind: RequestArtifactPathKind;
  expectedApplicationBytes: number;
  signal: AbortSignal;
  onChunk: ManagerArtifactChunkHandler;
}

export interface DownloadManagerArtifactOptions {
  requestId: string;
  artifactKind: RequestArtifactPathKind;
  signal: AbortSignal;
}

export interface ManagerArtifactDownload {
  blob: Blob;
  headers: ManagerArtifactResponseHeaders;
}

export interface ManagerArtifactTransportDependencies {
  fetch: typeof globalThis.fetch;
  gateProtectedRequest: (
    request: RetriableHttpRequest,
  ) => Promise<RetriableHttpRequest>;
  recoverProtectedRequest: ProtectedManagerRequestRecovery;
}

interface ProtectedFetchSuccess {
  response: Response;
  request: RetriableHttpRequest;
}

interface ProtectedFetchFailure {
  error: HttpAuthRefreshError;
  request: RetriableHttpRequest;
}

type ProtectedFetchResult = ProtectedFetchSuccess | ProtectedFetchFailure | null;

function artifactContentUrl(
  requestId: string,
  artifactKind: RequestArtifactPathKind,
): string {
  return `/api/admin/request-records/${encodeURIComponent(requestId)}/artifacts/${artifactKind}/content`;
}

function responseHeaders(response: Response): ManagerArtifactResponseHeaders {
  return {
    contentType:
      response.headers.get("content-type") || "application/octet-stream",
    httpContentEncoding: response.headers.get("content-encoding") || null,
    contentDisposition: response.headers.get("content-disposition") || "",
  };
}

async function cancelReader(
  reader: ReadableStreamDefaultReader<Uint8Array>,
): Promise<void> {
  try {
    await reader.cancel();
  } catch {
    // The primary completion/error remains authoritative.
  }
}

async function boundedErrorBody(response: Response): Promise<ArrayBuffer | null> {
  const reader = response.body?.getReader();
  if (!reader) return new ArrayBuffer(0);
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value || value.byteLength === 0) continue;
      totalBytes += value.byteLength;
      if (totalBytes > MAX_BINARY_MANAGER_ERROR_BYTES) {
        await cancelReader(reader);
        return null;
      }
      chunks.push(value);
    }
  } catch {
    return null;
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return bytes.buffer;
}

async function responseError(
  response: Response,
  request: RetriableHttpRequest,
): Promise<HttpAuthRefreshError> {
  const error: HttpAuthRefreshError = {
    config: request,
    response: {
      status: response.status,
      data: await boundedErrorBody(response),
      headers: response.headers,
    },
  };
  await hydrateBoundedManagerError(error);
  return error;
}

function preflightError(error: HttpAuthRefreshError): ManagerArtifactTransportError {
  const envelope = error.response?.data;
  const code =
    envelope &&
    typeof envelope === "object" &&
    "code" in envelope &&
    Number.isInteger(envelope.code)
      ? (envelope.code as number)
      : null;
  const serverMessage =
    envelope &&
    typeof envelope === "object" &&
    "msg" in envelope &&
    typeof envelope.msg === "string"
      ? envelope.msg
      : null;
  return new ManagerArtifactTransportError("preflight", {
    status: error.response?.status ?? null,
    code,
    serverMessage,
  });
}

function cancelledReadResult(
  applicationBytesRead: number,
  expectedApplicationBytes: number,
  headers: ManagerArtifactResponseHeaders,
): ManagerArtifactReadResult {
  return {
    completion: "cancelled",
    applicationBytesRead,
    expectedApplicationBytes,
    readVerified: false,
    metadataRefreshRequired: false,
    headers,
  };
}

function isProtectedFetchFailure(
  result: Exclude<ProtectedFetchResult, null>,
): result is ProtectedFetchFailure {
  return "error" in result;
}

export function createManagerArtifactTransport(
  dependencies: ManagerArtifactTransportDependencies,
) {
  const performFetch = async (
    request: RetriableHttpRequest,
    signal: AbortSignal,
  ): Promise<Response | null> => {
    if (signal.aborted) return null;
    try {
      return await dependencies.fetch(request.url!, {
        method: "GET",
        headers: request.headers as HeadersInit,
        credentials: "same-origin",
        cache: "no-store",
        redirect: "error",
        signal,
      });
    } catch (cause: unknown) {
      if (signal.aborted) return null;
      throw new ManagerArtifactTransportError("network", { cause });
    }
  };

  const protectedFetch = async (
    requestId: string,
    artifactKind: RequestArtifactPathKind,
    signal: AbortSignal,
  ): Promise<ProtectedFetchResult> => {
    const request: RetriableHttpRequest = {
      method: "GET",
      url: artifactContentUrl(requestId, artifactKind),
      headers: { Accept: "application/octet-stream" },
      signal,
    };
    if (signal.aborted) return null;
    try {
      await dependencies.gateProtectedRequest(request);
    } catch (cause) {
      if (signal.aborted) return null;
      throw cause;
    }
    if (signal.aborted) return null;

    let response = await performFetch(request, signal);
    if (!response) return null;
    if (response.status !== 401 || request._retry) {
      return { response, request };
    }

    const error = await responseError(response, request);
    if (signal.aborted) return null;
    try {
      await dependencies.recoverProtectedRequest(error);
    } catch (cause: unknown) {
      if (cause === error) return { error, request };
      throw cause;
    }
    if (signal.aborted) return null;
    response = await performFetch(request, signal);
    return response ? { response, request } : null;
  };

  const successfulResponse = async (
    result: ProtectedFetchResult,
  ): Promise<ProtectedFetchSuccess | null> => {
    if (!result) return null;
    if (isProtectedFetchFailure(result)) throw preflightError(result.error);
    if (result.response.ok) return result;
    throw preflightError(
      await responseError(result.response, result.request),
    );
  };

  const readArtifact = async (
    options: ReadManagerArtifactOptions,
  ): Promise<ManagerArtifactReadResult> => {
    const generation = currentAccountGeneration();
    const signal = accountRequestSignal(options.signal);
    if (
      !Number.isSafeInteger(options.expectedApplicationBytes) ||
      options.expectedApplicationBytes < 0
    ) {
      throw new ManagerArtifactTransportError("invalid-request");
    }
    const result = await successfulResponse(
      await protectedFetch(
        options.requestId,
        options.artifactKind,
        signal,
      ),
    );
    const headers = result
      ? responseHeaders(result.response)
      : {
          contentType: "application/octet-stream",
          httpContentEncoding: null,
          contentDisposition: "",
        };
    if (!result || signal.aborted) {
      return cancelledReadResult(
        0,
        options.expectedApplicationBytes,
        headers,
      );
    }

    const reader = result.response.body?.getReader();
    if (!reader) {
      if (signal.aborted) {
        return cancelledReadResult(
          0,
          options.expectedApplicationBytes,
          headers,
        );
      }
      if (options.expectedApplicationBytes === 0) {
        return {
          completion: "verified",
          applicationBytesRead: 0,
          expectedApplicationBytes: 0,
          readVerified: true,
          metadataRefreshRequired: true,
          headers,
        };
      }
      throw new ManagerArtifactTransportError("size-mismatch", {
        metadataRefreshRequired: true,
        applicationBytesRead: 0,
        expectedApplicationBytes: options.expectedApplicationBytes,
      });
    }

    let applicationBytesRead = 0;
    try {
      while (true) {
        let read: ReadableStreamReadResult<Uint8Array>;
        try {
          read = await reader.read();
        } catch (cause: unknown) {
          if (signal.aborted) {
            return cancelledReadResult(
              applicationBytesRead,
              options.expectedApplicationBytes,
              headers,
            );
          }
          throw new ManagerArtifactTransportError("post-header", {
            cause,
            metadataRefreshRequired: true,
            applicationBytesRead,
            expectedApplicationBytes: options.expectedApplicationBytes,
          });
        }
        if (read.done) break;
        const value = read.value;
        if (!value || value.byteLength === 0) continue;

        for (
          let offset = 0;
          offset < value.byteLength;
          offset += MAX_ARTIFACT_TRANSFER_CHUNK_BYTES
        ) {
          if (signal.aborted) {
            await cancelReader(reader);
            return cancelledReadResult(
              applicationBytesRead,
              options.expectedApplicationBytes,
              headers,
            );
          }
          const end = Math.min(
            value.byteLength,
            offset + MAX_ARTIFACT_TRANSFER_CHUNK_BYTES,
          );
          const chunk = value.slice(offset, end).buffer;
          if (
            applicationBytesRead + chunk.byteLength >
            options.expectedApplicationBytes
          ) {
            await cancelReader(reader);
            throw new ManagerArtifactTransportError("size-mismatch", {
              metadataRefreshRequired: true,
              applicationBytesRead:
                applicationBytesRead + chunk.byteLength,
              expectedApplicationBytes: options.expectedApplicationBytes,
            });
          }
          applicationBytesRead += chunk.byteLength;
          let decision: ManagerArtifactChunkDecision;
          try {
            decision = await options.onChunk(chunk, {
              applicationBytesRead,
              expectedApplicationBytes: options.expectedApplicationBytes,
            });
          } catch (cause: unknown) {
            await cancelReader(reader);
            if (signal.aborted) {
              return cancelledReadResult(
                applicationBytesRead,
                options.expectedApplicationBytes,
                headers,
              );
            }
            throw new ManagerArtifactTransportError("consumer", {
              cause,
              applicationBytesRead,
              expectedApplicationBytes: options.expectedApplicationBytes,
            });
          }
          if (signal.aborted) {
            await cancelReader(reader);
            return cancelledReadResult(applicationBytesRead, options.expectedApplicationBytes, headers);
          }
          if (decision?.type === "stop") {
            await cancelReader(reader);
            return {
              completion: "controlled-stop",
              applicationBytesRead,
              expectedApplicationBytes: options.expectedApplicationBytes,
              readVerified: false,
              metadataRefreshRequired: false,
              stopReason: decision.reason || "controlled-stop",
              headers,
            };
          }
        }
      }
    } finally {
      reader.releaseLock();
    }

    if (applicationBytesRead !== options.expectedApplicationBytes) {
      throw new ManagerArtifactTransportError("size-mismatch", {
        metadataRefreshRequired: true,
        applicationBytesRead,
        expectedApplicationBytes: options.expectedApplicationBytes,
      });
    }
    assertAccountGeneration(generation);
    return {
      completion: "verified",
      applicationBytesRead,
      expectedApplicationBytes: options.expectedApplicationBytes,
      readVerified: true,
      metadataRefreshRequired: true,
      headers,
    };
  };

  const downloadArtifact = async (
    options: DownloadManagerArtifactOptions,
  ): Promise<ManagerArtifactDownload> => {
    const generation = currentAccountGeneration();
    const signal = accountRequestSignal(options.signal);
    const result = await successfulResponse(
      await protectedFetch(
        options.requestId,
        options.artifactKind,
        signal,
      ),
    );
    if (!result || signal.aborted) {
      throw new ManagerArtifactTransportError("cancelled");
    }
    try {
      const blob = await result.response.blob();
      if (signal.aborted) throw new ManagerArtifactTransportError("cancelled");
      assertAccountGeneration(generation);
      return {
        blob,
        headers: responseHeaders(result.response),
      };
    } catch (cause: unknown) {
      if (signal.aborted) {
        throw new ManagerArtifactTransportError("cancelled", { cause });
      }
      throw new ManagerArtifactTransportError("post-header", {
        cause,
        metadataRefreshRequired: true,
      });
    }
  };

  return { readArtifact, downloadArtifact };
}
