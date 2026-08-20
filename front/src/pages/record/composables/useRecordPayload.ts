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

export interface RequestArtifactContentState {
  loadingAction: ArtifactContentAction | null;
  lastAction: ArtifactContentAction | null;
  error: string | null;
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

const PATH_KIND: Record<RequestArtifactKind, RequestArtifactPathKind> = {
  DOWNSTREAM_REQUEST: "downstream-request",
  UPSTREAM_REQUEST: "upstream-request",
};

const createContentState = (): RequestArtifactContentState =>
  reactive({
    loadingAction: null,
    lastAction: null,
    error: null,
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
      artifact.capture_outcome === "COMPLETE" &&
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
      artifact.capture_outcome === "COMPLETE" &&
      artifact.object_state === "PRESENT",
  );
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
  const match = /^attachment;\s*filename="(cyder-[0-9a-f-]+-(?:downstream-request|upstream-request)\.(?:json|txt|bin))"$/.exec(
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

function validateArtifactList(
  requestId: string,
  value: RequestArtifactList,
): RequestArtifactList {
  if (
    value.artifact_schema_version !== 1 ||
    value.request_id !== requestId ||
    value.artifacts.length > 2
  ) {
    throw new Error("request Artifact metadata contract mismatch");
  }
  const kinds = new Set(value.artifacts.map((artifact) => artifact.artifact_kind));
  if (kinds.size !== value.artifacts.length) {
    throw new Error("request Artifact metadata contains duplicate kinds");
  }
  return {
    ...value,
    artifacts: [...value.artifacts].sort((left, right) =>
      left.artifact_kind.localeCompare(right.artifact_kind),
    ),
  };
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
  const downstream = createContentState();
  const upstream = createContentState();
  let metadataController: AbortController | null = null;
  let metadataGeneration = 0;
  let metadataRequest: Promise<void> | null = null;
  const contentControllers: Partial<Record<RequestArtifactKind, AbortController>> = {};
  const contentGenerations: Record<RequestArtifactKind, number> = {
    DOWNSTREAM_REQUEST: 0,
    UPSTREAM_REQUEST: 0,
  };

  const contentState = (kind: RequestArtifactKind) =>
    kind === "DOWNSTREAM_REQUEST" ? downstream : upstream;

  const clearContentState = (kind: RequestArtifactKind) => {
    const state = contentState(kind);
    state.loadingAction = null;
    state.lastAction = null;
    state.error = null;
    state.preview = null;
    state.previewMode = null;
    state.previewUnavailable = null;
  };

  const cancelContent = (kind: RequestArtifactKind) => {
    contentControllers[kind]?.abort();
    delete contentControllers[kind];
    contentGenerations[kind] += 1;
    clearContentState(kind);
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
    cancelContent("DOWNSTREAM_REQUEST");
    cancelContent("UPSTREAM_REQUEST");
  };

  const artifactFor = (kind: RequestArtifactKind) =>
    metadata.value?.artifacts.find(
      (artifact) => artifact.artifact_kind === kind,
    ) ?? null;

  const acceptMetadata = (value: RequestArtifactList) => {
    metadata.value = value;
    metadataLoaded.value = true;
    for (const kind of [
      "DOWNSTREAM_REQUEST",
      "UPSTREAM_REQUEST",
    ] as const) {
      if (!canDownloadArtifact(artifactFor(kind))) cancelContent(kind);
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

  const contentErrorMessage = (cause: unknown) => {
    switch (artifactErrorCode(cause)) {
      case 1305:
        return translate("recordPage.payload.errors.missing");
      case 1306:
        return translate("recordPage.payload.errors.corrupt");
      case 1309:
        return translate("recordPage.payload.errors.storageUnavailable");
      default:
        return translate("recordPage.payload.errors.content");
    }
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
        state.error = contentErrorMessage(cause);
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
    downstream,
    upstream,
    artifactFor,
    loadMetadata,
    retryMetadata,
    previewArtifact,
    downloadArtifact,
    retryContent,
    reset,
  };
}
