import type {
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
} from "../../../services/types/records.ts";
import type { PayloadAnalysisResultSlot } from "../composables/useRecordPayloadAnalysis.ts";

export const PAYLOAD_EXPORT_SCHEMA_VERSION = 1 as const;
const REQUEST_UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

const artifactPaths: Record<RequestArtifactKind, string> = {
  DOWNSTREAM_REQUEST: "downstream-request",
  UPSTREAM_REQUEST: "upstream-request",
  UPSTREAM_RESPONSE: "upstream-response",
  DOWNSTREAM_RESPONSE: "downstream-response",
};

export type PayloadExportResultKind = "json-diff" | "text-search" | "sse-events";

export interface BrowserBlobDownload {
  blob: Blob;
  filename: string;
}

export interface BrowserBlobSaveDependencies {
  createObjectURL(blob: Blob): string;
  revokeObjectURL(url: string): void;
  createAnchor(): {
    href: string;
    download: string;
    rel: string;
    click(): void;
    remove(): void;
  };
  appendAnchor(anchor: ReturnType<BrowserBlobSaveDependencies["createAnchor"]>): void;
}

export function assertPayloadRequestId(requestId: string): string {
  if (!REQUEST_UUID.test(requestId)) throw new Error("invalid Payload request UUID");
  return requestId;
}

export function payloadArtifactDownloadFilename(
  requestId: string,
  artifact: RequestArtifactMetadata,
  contentDisposition = "",
): string {
  const safeRequestId = assertPayloadRequestId(requestId);
  const extension =
    artifact.content_encoding === "IDENTITY" && artifact.content_type === "JSON"
      ? "json"
      : artifact.content_encoding === "IDENTITY" && artifact.content_type === "TEXT"
        ? "txt"
        : "bin";
  const fallback = `cyder-${safeRequestId}-${artifactPaths[artifact.artifact_kind]}.${extension}`;
  const match = /^attachment;\s*filename="(cyder-[0-9a-f-]+-(?:downstream-request|upstream-request|upstream-response|downstream-response)\.(?:json|txt|bin))"$/.exec(
    contentDisposition,
  );
  return match?.[1] === fallback ? match[1] : fallback;
}

export function saveBrowserBlob(
  download: BrowserBlobDownload,
  dependencies: BrowserBlobSaveDependencies = {
    createObjectURL: (blob) => URL.createObjectURL(blob),
    revokeObjectURL: (url) => URL.revokeObjectURL(url),
    createAnchor: () => document.createElement("a"),
    appendAnchor: (anchor) => document.body.appendChild(anchor as HTMLAnchorElement),
  },
): void {
  const objectUrl = dependencies.createObjectURL(download.blob);
  let anchor: ReturnType<BrowserBlobSaveDependencies["createAnchor"]> | null = null;
  try {
    anchor = dependencies.createAnchor();
    anchor.href = objectUrl;
    anchor.download = download.filename;
    anchor.rel = "noopener";
    dependencies.appendAnchor(anchor);
    anchor.click();
  } finally {
    anchor?.remove();
    dependencies.revokeObjectURL(objectUrl);
  }
}

export function exportResultKind(
  slot: PayloadAnalysisResultSlot | null,
): PayloadExportResultKind | null {
  const kind = slot?.result.result.kind;
  return kind === "json-diff" || kind === "text-search" || kind === "sse-events"
    ? kind
    : null;
}

export function payloadExportFilename(
  requestId: string,
  resultKind: PayloadExportResultKind,
): string {
  return `cyder-${assertPayloadRequestId(requestId)}-${resultKind}.json`;
}

function rangeEvidence(result: Record<string, unknown>) {
  const stages = Array.isArray(result.stages)
    ? (result.stages as Array<Record<string, unknown>>)
    : [];
  const scanRanges = stages.map((stage) => ({
      artifact_kind: stage.artifactKind,
      range: stage.scanRange,
    }));
  const readVerification = stages.map((stage) => ({
      artifact_kind: stage.artifactKind,
      read_verified: stage.readVerified === true,
    }));
  if (result.kind === "json-diff" && result.sides && typeof result.sides === "object") {
    for (const side of Object.values(result.sides as Record<string, unknown>)) {
      if (!side || typeof side !== "object") continue;
      const value = side as Record<string, unknown>;
      scanRanges.push({
        artifact_kind: value.artifactKind,
        range: { start: 0, end: value.sourceBytes },
      });
      readVerification.push({
        artifact_kind: value.artifactKind,
        read_verified: value.readVerified === true,
      });
    }
  }
  return { scan_ranges: scanRanges, read_verification: readVerification };
}

export function buildPayloadAnalysisExport(input: {
  slot: PayloadAnalysisResultSlot;
  metadata: RequestArtifactList;
  generatedAt: string;
}) {
  const resultKind = exportResultKind(input.slot);
  if (!resultKind) throw new Error("Payload result is not exportable");
  if (input.metadata.request_id !== input.slot.requestId) {
    throw new Error("Payload export request identity mismatch");
  }
  const result = input.slot.result.result as Record<string, unknown>;
  const byKind = new Map(
    input.metadata.artifacts.map((artifact) => [artifact.artifact_kind, artifact]),
  );
  const evidence = input.slot.artifactIdentities.map((identity) => {
    const current = byKind.get(identity.artifactKind);
    if (!current) throw new Error("Payload export evidence is unavailable");
    return {
      artifact_kind: identity.artifactKind,
      capture_outcome: current.capture_outcome,
      partial_reason: current.partial_reason,
      object_state: current.object_state,
      captured_at: identity.capturedAt,
      object_state_updated_at: identity.objectStateUpdatedAt,
      original_size_bytes: identity.originalSizeBytes,
      stored_size_bytes: identity.storedSizeBytes,
      content_sha256: identity.contentSha256,
      object_sha256: identity.objectSha256,
      storage_backend: identity.storageBackend,
    };
  });
  const ranges = rangeEvidence(result);
  return {
    schema_version: PAYLOAD_EXPORT_SCHEMA_VERSION,
    client_derived: true,
    result_kind: resultKind,
    generated_at: input.generatedAt,
    request_id: input.slot.requestId,
    artifacts: evidence,
    action_parameters: input.slot.parameters,
    scan_ranges: ranges.scan_ranges,
    read_verification: ranges.read_verification,
    analysis_complete:
      input.slot.result.completion === "complete" && result.analysisComplete !== false,
    truncated: input.slot.result.completion === "truncated" || result.truncated === true,
    stop_reason: input.slot.result.stopReason,
    result,
  };
}

export function payloadExportBlob(value: ReturnType<typeof buildPayloadAnalysisExport>): Blob {
  return new Blob([JSON.stringify(value, null, 2)], {
    type: "application/json;charset=utf-8",
  });
}

export function markedPreviewText(value: unknown): string {
  if (!value || typeof value !== "object") return "";
  const preview = value as {
    text?: unknown;
    truncated?: unknown;
    originalUtf8Bytes?: unknown;
    originalCodePoints?: unknown;
  };
  if (typeof preview.text !== "string") return "";
  return preview.truncated === true
    ? `${preview.text}\n[PREVIEW ONLY — truncated from ${String(preview.originalUtf8Bytes)} UTF-8 bytes / ${String(preview.originalCodePoints)} code points]`
    : preview.text;
}
