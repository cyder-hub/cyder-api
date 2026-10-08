import { reactive, ref } from "vue";
import type {
  RequestArtifactContentResponse,
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
  RequestArtifactPathKind,
} from "@/services/types";

export const MAX_INLINE_ARTIFACT_BYTES = 2 * 1024 * 1024;

type Translate = (key: string, named?: Record<string, unknown>) => string;
export type ArtifactContentAction = "preview" | "download";
export type ArtifactPreviewMode = "formatted-json" | "plain-text";
export type ArtifactPreviewUnavailableReason = "non-utf8";
export type ArtifactPairComparison = "equal" | "different";
export type ArtifactContentErrorKind =
  | "stage-not-formed"
  | "capture-failed"
  | "missing"
  | "corrupt"
  | "storage-unavailable"
  | "audit-unavailable"
  | "evidence-inconsistent"
  | "content";

export interface RequestArtifactContentState {
  loadingAction: ArtifactContentAction | null;
  lastAction: ArtifactContentAction | null;
  error: string | null;
  errorKind: ArtifactContentErrorKind | null;
  preview: string | null;
  previewMode: ArtifactPreviewMode | null;
  previewUnavailable: ArtifactPreviewUnavailableReason | null;
}

export interface RequestArtifactApi {
  getRequestRecordArtifacts: (
    requestId: string,
    signal?: AbortSignal,
  ) => Promise<RequestArtifactList>;
  getRequestRecordArtifactContent: (
    requestId: string,
    artifactKind: RequestArtifactPathKind,
    signal?: AbortSignal,
  ) => Promise<RequestArtifactContentResponse>;
}

export interface ArtifactDownload {
  body: ArrayBuffer;
  contentType: string;
  filename: string;
}

export type SaveArtifactDownload = (download: ArtifactDownload) => void | Promise<void>;

export const REQUEST_ARTIFACT_KINDS = [
  "DOWNSTREAM_REQUEST",
  "UPSTREAM_REQUEST",
  "UPSTREAM_RESPONSE",
  "DOWNSTREAM_RESPONSE",
] as const satisfies readonly RequestArtifactKind[];

export const PATH_KIND: Record<RequestArtifactKind, RequestArtifactPathKind> = {
  DOWNSTREAM_REQUEST: "downstream-request",
  UPSTREAM_REQUEST: "upstream-request",
  UPSTREAM_RESPONSE: "upstream-response",
  DOWNSTREAM_RESPONSE: "downstream-response",
};

const ARTIFACT_ORDER = new Map<RequestArtifactKind, number>(
  REQUEST_ARTIFACT_KINDS.map((kind, index) => [kind, index] as const),
);
const CAPTURE_OUTCOMES = new Set(["COMPLETE", "PARTIAL", "FAILED"]);
const PARTIAL_REASONS = new Set([
  "EXECUTION_INTERRUPTED",
  "CLIENT_CANCELLED",
  "TIMEOUT",
  "BODY_LIMIT_EXCEEDED",
  "CAPTURE_CAPACITY_EXHAUSTED",
  "CAPTURE_STORAGE_INTERRUPTED",
  "SHUTDOWN_INTERRUPTED",
]);
const FAILURE_CODES = new Set([
  "BODY_READ_FAILED",
  "BODY_DECODE_FAILED",
  "BODY_LIMIT_EXCEEDED",
  "BODY_BUILD_FAILED",
  "ITEM_CAPACITY_EXHAUSTED",
  "BYTE_CAPACITY_EXHAUSTED",
  "DISK_RESERVE_EXHAUSTED",
  "WRITER_UNAVAILABLE",
  "COMPRESSION_FAILED",
  "OBJECT_WRITE_FAILED",
  "OBJECT_FINALIZE_FAILED",
  "OBJECT_CONFLICT",
  "COMPLETION_TIMEOUT",
  "SHUTDOWN_INTERRUPTED",
]);
const CONTENT_TYPES = new Set(["JSON", "TEXT", "BINARY", "UNKNOWN"]);
const CONTENT_ENCODINGS = new Set(["IDENTITY", "GZIP", "OTHER"]);
const OBJECT_STATES = new Set(["PRESENT", "NOT_CREATED", "MISSING", "CORRUPT"]);
const SHA256 = /^[0-9a-f]{64}$/;

const createContentState = (): RequestArtifactContentState =>
  reactive({
    loadingAction: null,
    lastAction: null,
    error: null,
    errorKind: null,
    preview: null,
    previewMode: null,
    previewUnavailable: null,
  });

export function formatArtifactBytes(value: number | null): string {
  if (value == null || !Number.isFinite(value) || value < 0) return "/";
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(2)} KiB`;
  return `${(value / (1024 * 1024)).toFixed(2)} MiB`;
}

export function canPreviewArtifact(
  artifact: RequestArtifactMetadata | null | undefined,
): boolean {
  return Boolean(
    artifact &&
      artifact.capture_outcome !== "FAILED" &&
      artifact.object_state === "PRESENT" &&
      artifact.content_encoding === "IDENTITY" &&
      artifact.original_size_bytes != null &&
      artifact.original_size_bytes <= MAX_INLINE_ARTIFACT_BYTES &&
      (artifact.content_type === "JSON" || artifact.content_type === "TEXT"),
  );
}

export function canDownloadArtifact(
  artifact: RequestArtifactMetadata | null | undefined,
): boolean {
  return Boolean(
    artifact &&
      artifact.capture_outcome !== "FAILED" &&
      artifact.object_state === "PRESENT",
  );
}

export function compareCompleteArtifactPair(
  left: RequestArtifactMetadata | null | undefined,
  right: RequestArtifactMetadata | null | undefined,
): ArtifactPairComparison | null {
  if (
    left?.capture_outcome !== "COMPLETE" ||
    right?.capture_outcome !== "COMPLETE" ||
    left.content_sha256 == null ||
    right.content_sha256 == null
  ) {
    return null;
  }
  return left.content_sha256 === right.content_sha256 ? "equal" : "different";
}

export function decodeArtifactPreview(
  artifact: RequestArtifactMetadata,
  body: ArrayBuffer,
): {
  preview: string | null;
  mode: ArtifactPreviewMode | null;
  unavailable: ArtifactPreviewUnavailableReason | null;
} {
  if (
    !canPreviewArtifact(artifact) ||
    body.byteLength > MAX_INLINE_ARTIFACT_BYTES
  ) {
    return { preview: null, mode: null, unavailable: null };
  }
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(body);
  } catch {
    return { preview: null, mode: null, unavailable: "non-utf8" };
  }
  if (artifact.content_type === "JSON") {
    try {
      return {
        preview: JSON.stringify(JSON.parse(text), null, 2),
        mode: "formatted-json",
        unavailable: null,
      };
    } catch {
      return { preview: text, mode: "plain-text", unavailable: null };
    }
  }
  return { preview: text, mode: "plain-text", unavailable: null };
}

function fallbackDownloadFilename(
  requestId: string,
  kind: RequestArtifactKind,
  artifact: RequestArtifactMetadata,
): string {
  const extension =
    artifact.content_encoding === "IDENTITY" && artifact.content_type === "JSON"
      ? "json"
      : artifact.content_encoding === "IDENTITY" && artifact.content_type === "TEXT"
        ? "txt"
        : "bin";
  const safeRequestId = requestId.replace(/[^0-9a-f-]/g, "_");
  return `cyder-${safeRequestId}-${PATH_KIND[kind]}.${extension}`;
}

export function safeArtifactDownloadFilename(
  contentDisposition: string,
  requestId: string,
  kind: RequestArtifactKind,
  artifact: RequestArtifactMetadata,
): string {
  const fallback = fallbackDownloadFilename(requestId, kind, artifact);
  const match = /^attachment;\s*filename="(cyder-[0-9a-f-]+-(?:downstream-request|upstream-request|upstream-response|downstream-response)\.(?:json|txt|bin))"$/.exec(
    contentDisposition,
  );
  return match?.[1] === fallback ? match[1] : fallback;
}

function saveDownloadInBrowser(download: ArtifactDownload): void {
  const objectUrl = URL.createObjectURL(
    new Blob([download.body], {
      type: download.contentType || "application/octet-stream",
    }),
  );
  const link = document.createElement("a");
  link.href = objectUrl;
  link.download = download.filename;
  link.rel = "noopener";
  document.body.appendChild(link);
  link.click();
  link.remove();
  globalThis.setTimeout(() => URL.revokeObjectURL(objectUrl), 0);
}

function isAbortError(cause: unknown, signal: AbortSignal): boolean {
  if (signal.aborted) return true;
  if (!cause || typeof cause !== "object") return false;
  const error = cause as { name?: unknown; code?: unknown };
  return (
    error.name === "AbortError" ||
    error.name === "CanceledError" ||
    error.code === "ERR_CANCELED"
  );
}

function artifactErrorCode(cause: unknown): number | null {
  if (!cause || typeof cause !== "object" || !("response" in cause)) return null;
  const response = (cause as { response?: { data?: { code?: unknown } } }).response;
  return typeof response?.data?.code === "number" ? response.data.code : null;
}

export function validateArtifactList(
  requestId: string,
  value: RequestArtifactList,
): RequestArtifactList {
  const statusIsValid =
    value.downstream_http_status == null ||
    (Number.isInteger(value.downstream_http_status) &&
      value.downstream_http_status >= 100 &&
      value.downstream_http_status <= 599);
  const actualFactsAreValid =
    value.actual_response_mode === "NOT_FORMED"
      ? value.downstream_http_status == null
      : (value.actual_response_mode === "NON_STREAMING" ||
          value.actual_response_mode === "STREAMING") &&
        value.downstream_http_status != null &&
        statusIsValid;
  if (
    value.artifact_schema_version !== 4 ||
    value.request_id !== requestId ||
    value.artifacts.length > REQUEST_ARTIFACT_KINDS.length ||
    !actualFactsAreValid
  ) {
    throw new Error("request Artifact metadata contract mismatch");
  }
  if (
    value.artifacts.some(
      (artifact) => !ARTIFACT_ORDER.has(artifact.artifact_kind),
    )
  ) {
    throw new Error("request Artifact metadata contains an unknown kind");
  }
  const kinds = new Set(value.artifacts.map((artifact) => artifact.artifact_kind));
  if (kinds.size !== value.artifacts.length) {
    throw new Error("request Artifact metadata contains duplicate kinds");
  }
  if (
    value.artifacts.some(
      (artifact, index) =>
        index > 0 &&
        ARTIFACT_ORDER.get(value.artifacts[index - 1]!.artifact_kind)! >=
          ARTIFACT_ORDER.get(artifact.artifact_kind)!,
    )
  ) {
    throw new Error("request Artifact metadata is not canonically ordered");
  }
  if (value.artifacts.some((artifact) => !artifactContractIsValid(artifact))) {
    throw new Error("request Artifact metadata contains an invalid v4 manifest");
  }
  return {
    ...value,
    artifacts: [...value.artifacts],
  };
}

function isNonNegativeInteger(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) >= 0;
}

function isNullableNonNegativeInteger(value: unknown): boolean {
  return value == null || isNonNegativeInteger(value);
}

function artifactContractIsValid(artifact: RequestArtifactMetadata): boolean {
  if (
    !CAPTURE_OUTCOMES.has(artifact.capture_outcome) ||
    artifact.body_representation !== "EXACT_APPLICATION_BODY_V1" ||
    !CONTENT_TYPES.has(artifact.content_type) ||
    !CONTENT_ENCODINGS.has(artifact.content_encoding) ||
    !OBJECT_STATES.has(artifact.object_state) ||
    !isNonNegativeInteger(artifact.captured_at) ||
    !isNonNegativeInteger(artifact.object_state_updated_at) ||
    !isNullableNonNegativeInteger(artifact.last_verified_at)
  ) {
    return false;
  }

  if (artifact.capture_outcome === "FAILED") {
    return (
      artifact.partial_reason == null &&
      artifact.failure_code != null &&
      FAILURE_CODES.has(artifact.failure_code) &&
      artifact.storage_format == null &&
      isNullableNonNegativeInteger(artifact.original_size_bytes) &&
      artifact.stored_size_bytes == null &&
      artifact.content_sha256 == null &&
      artifact.object_sha256 == null &&
      artifact.storage_backend == null &&
      artifact.object_state === "NOT_CREATED" &&
      artifact.last_verified_at == null
    );
  }

  const outcomeFieldsAreValid =
    artifact.capture_outcome === "COMPLETE"
      ? artifact.partial_reason == null
      : artifact.partial_reason != null &&
        PARTIAL_REASONS.has(artifact.partial_reason);
  return (
    outcomeFieldsAreValid &&
    artifact.failure_code == null &&
    artifact.storage_format === "GZIP_V1" &&
    isNonNegativeInteger(artifact.original_size_bytes) &&
    isNonNegativeInteger(artifact.stored_size_bytes) &&
    artifact.stored_size_bytes > 0 &&
    artifact.content_sha256 != null &&
    SHA256.test(artifact.content_sha256) &&
    artifact.object_sha256 != null &&
    SHA256.test(artifact.object_sha256) &&
    (artifact.storage_backend === "LOCAL" || artifact.storage_backend === "S3") &&
    artifact.object_state !== "NOT_CREATED"
  );
}

export function artifactContentErrorPresentation(
  cause: unknown,
  translate: Translate,
): { kind: ArtifactContentErrorKind; message: string } {
  switch (artifactErrorCode(cause)) {
    case 1303:
      return {
        kind: "stage-not-formed",
        message: translate("recordPage.payload.errors.stageNotFormed"),
      };
    case 1304:
      return {
        kind: "capture-failed",
        message: translate("recordPage.payload.errors.captureFailed"),
      };
    case 1305:
      return {
        kind: "missing",
        message: translate("recordPage.payload.errors.missing"),
      };
    case 1306:
      return {
        kind: "corrupt",
        message: translate("recordPage.payload.errors.corrupt"),
      };
    case 1309:
      return {
        kind: "storage-unavailable",
        message: translate("recordPage.payload.errors.storageUnavailable"),
      };
    case 1311:
      return {
        kind: "evidence-inconsistent",
        message: translate("recordPage.payload.errors.evidenceInconsistent"),
      };
    case 1312:
      return {
        kind: "audit-unavailable",
        message: translate("recordPage.payload.errors.auditUnavailable"),
      };
    default:
      return {
        kind: "content",
        message: translate("recordPage.payload.errors.content"),
      };
  }
}

export function useRecordPayload(
  translate: Translate,
  api: RequestArtifactApi,
  saveDownload: SaveArtifactDownload = saveDownloadInBrowser,
) {
  const metadataLoading = ref(false);
  const metadataError = ref<string | null>(null);
  const metadata = ref<RequestArtifactList | null>(null);
  const metadataLoaded = ref(false);
  const activeRequestId = ref("");
  const downstreamRequest = createContentState();
  const upstreamRequest = createContentState();
  const upstreamResponse = createContentState();
  const downstreamResponse = createContentState();
  const contentStates: Record<RequestArtifactKind, RequestArtifactContentState> = {
    DOWNSTREAM_REQUEST: downstreamRequest,
    UPSTREAM_REQUEST: upstreamRequest,
    UPSTREAM_RESPONSE: upstreamResponse,
    DOWNSTREAM_RESPONSE: downstreamResponse,
  };
  let metadataController: AbortController | null = null;
  let metadataGeneration = 0;
  let metadataRequest: Promise<void> | null = null;
  const contentControllers: Partial<Record<RequestArtifactKind, AbortController>> = {};
  const contentGenerations: Record<RequestArtifactKind, number> = {
    DOWNSTREAM_REQUEST: 0,
    UPSTREAM_REQUEST: 0,
    UPSTREAM_RESPONSE: 0,
    DOWNSTREAM_RESPONSE: 0,
  };

  const contentState = (kind: RequestArtifactKind) => contentStates[kind];

  const clearContentState = (kind: RequestArtifactKind) => {
    const state = contentState(kind);
    state.loadingAction = null;
    state.lastAction = null;
    state.error = null;
    state.errorKind = null;
    state.preview = null;
    state.previewMode = null;
    state.previewUnavailable = null;
  };

  const cancelContent = (
    kind: RequestArtifactKind,
    options: { clear?: boolean } = {},
  ) => {
    contentControllers[kind]?.abort();
    delete contentControllers[kind];
    contentGenerations[kind] += 1;
    if (options.clear !== false) {
      clearContentState(kind);
    } else {
      const state = contentState(kind);
      state.loadingAction = null;
      state.preview = null;
      state.previewMode = null;
      state.previewUnavailable = null;
    }
  };

  const reset = () => {
    metadataController?.abort();
    metadataController = null;
    metadataGeneration += 1;
    metadataRequest = null;
    metadataLoading.value = false;
    metadataError.value = null;
    metadata.value = null;
    metadataLoaded.value = false;
    activeRequestId.value = "";
    for (const kind of REQUEST_ARTIFACT_KINDS) cancelContent(kind);
  };

  const artifactFor = (kind: RequestArtifactKind) =>
    metadata.value?.artifacts.find(
      (artifact) => artifact.artifact_kind === kind,
    ) ?? null;

  const acceptMetadata = (value: RequestArtifactList) => {
    metadata.value = value;
    metadataLoaded.value = true;
    for (const kind of REQUEST_ARTIFACT_KINDS) {
      if (!canDownloadArtifact(artifactFor(kind))) {
        cancelContent(kind, { clear: false });
      }
    }
  };

  const loadMetadata = (
    requestId: string,
    options: { force?: boolean } = {},
  ): Promise<void> => {
    if (!requestId) return Promise.resolve();
    if (activeRequestId.value && activeRequestId.value !== requestId) reset();
    activeRequestId.value = requestId;
    if (!options.force && metadataLoaded.value) return Promise.resolve();
    if (!options.force && metadataRequest) return metadataRequest;

    metadataController?.abort();
    const controller = new AbortController();
    metadataController = controller;
    const generation = ++metadataGeneration;
    metadataLoading.value = true;
    metadataError.value = null;
    if (options.force) metadataLoaded.value = false;
    const pending = (async () => {
      try {
        const result = validateArtifactList(
          requestId,
          await api.getRequestRecordArtifacts(requestId, controller.signal),
        );
        if (
          generation === metadataGeneration &&
          activeRequestId.value === requestId
        ) {
          acceptMetadata(result);
        }
      } catch (cause: unknown) {
        if (
          generation === metadataGeneration &&
          activeRequestId.value === requestId &&
          !isAbortError(cause, controller.signal)
        ) {
          metadataError.value = translate("recordPage.payload.errors.metadata");
        }
      } finally {
        if (generation === metadataGeneration) {
          metadataLoading.value = false;
          metadataRequest = null;
          if (metadataController === controller) metadataController = null;
        }
      }
    })();
    metadataRequest = pending;
    return pending;
  };

  const runContentAction = async (
    kind: RequestArtifactKind,
    action: ArtifactContentAction,
  ) => {
    const requestId = activeRequestId.value;
    const artifact = artifactFor(kind);
    if (
      !requestId ||
      !artifact ||
      (action === "preview"
        ? !canPreviewArtifact(artifact)
        : !canDownloadArtifact(artifact))
    ) {
      return;
    }
    contentControllers[kind]?.abort();
    const controller = new AbortController();
    contentControllers[kind] = controller;
    const generation = ++contentGenerations[kind];
    const state = contentState(kind);
    state.loadingAction = action;
    state.lastAction = action;
    state.error = null;
    state.errorKind = null;
    if (action === "preview") {
      state.preview = null;
      state.previewMode = null;
      state.previewUnavailable = null;
    }
    try {
      const response = await api.getRequestRecordArtifactContent(
        requestId,
        PATH_KIND[kind],
        controller.signal,
      );
      if (
        generation !== contentGenerations[kind] ||
        activeRequestId.value !== requestId
      ) {
        return;
      }
      if (response.status !== 200) {
        throw new Error("request Artifact content response was not successful");
      }
      if (action === "preview") {
        const preview = decodeArtifactPreview(artifact, response.body);
        state.preview = preview.preview;
        state.previewMode = preview.mode;
        state.previewUnavailable = preview.unavailable;
      } else {
        await saveDownload({
          body: response.body,
          contentType:
            response.headers.content_type || "application/octet-stream",
          filename: safeArtifactDownloadFilename(
            response.headers.content_disposition,
            requestId,
            kind,
            artifact,
          ),
        });
      }
    } catch (cause: unknown) {
      if (
        generation === contentGenerations[kind] &&
        activeRequestId.value === requestId &&
        !isAbortError(cause, controller.signal)
      ) {
        const presentation = artifactContentErrorPresentation(cause, translate);
        state.error = presentation.message;
        state.errorKind = presentation.kind;
        await loadMetadata(requestId, { force: true });
      }
    } finally {
      if (generation === contentGenerations[kind]) {
        state.loadingAction = null;
        if (contentControllers[kind] === controller) {
          delete contentControllers[kind];
        }
      }
    }
  };

  const previewArtifact = (kind: RequestArtifactKind) =>
    runContentAction(kind, "preview");
  const downloadArtifact = (kind: RequestArtifactKind) =>
    runContentAction(kind, "download");
  const retryContent = (kind: RequestArtifactKind) => {
    const action = contentState(kind).lastAction;
    return action ? runContentAction(kind, action) : Promise.resolve();
  };
  const retryMetadata = () =>
    activeRequestId.value
      ? loadMetadata(activeRequestId.value, { force: true })
      : Promise.resolve();

  return {
    metadataLoading,
    metadataError,
    metadata,
    metadataLoaded,
    activeRequestId,
    contentStates,
    downstreamRequest,
    upstreamRequest,
    upstreamResponse,
    downstreamResponse,
    artifactFor,
    loadMetadata,
    retryMetadata,
    previewArtifact,
    downloadArtifact,
    retryContent,
    cancelContent,
    reset,
  };
}
