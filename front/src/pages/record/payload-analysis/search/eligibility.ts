import type {
  RequestArtifactKind,
  RequestArtifactMetadata,
  RequestArtifactPathKind,
} from "../../../../services/types/records.ts";
import type { PayloadAnalysisStreamDescriptor } from "../contracts.ts";

export const PAYLOAD_STAGE_ORDER: readonly RequestArtifactKind[] = [
  "DOWNSTREAM_REQUEST",
  "UPSTREAM_REQUEST",
  "UPSTREAM_RESPONSE",
  "DOWNSTREAM_RESPONSE",
];

export type SearchStageSkipReason =
  | "metadata-unavailable"
  | "capture-failed"
  | "object-not-present"
  | "source-encoded"
  | "content-not-text"
  | "size-unavailable";

export type SearchStagePlanEntry =
  | {
      artifactKind: RequestArtifactKind;
      status: "readable";
      stream: PayloadAnalysisStreamDescriptor;
    }
  | {
      artifactKind: RequestArtifactKind;
      status: "skipped";
      reason: SearchStageSkipReason;
    };

const artifactPathKinds: Record<RequestArtifactKind, RequestArtifactPathKind> = {
  DOWNSTREAM_REQUEST: "downstream-request",
  UPSTREAM_REQUEST: "upstream-request",
  UPSTREAM_RESPONSE: "upstream-response",
  DOWNSTREAM_RESPONSE: "downstream-response",
};

export function evaluateSearchStage(
  metadata: RequestArtifactMetadata | null,
): SearchStagePlanEntry {
  const artifactKind = metadata?.artifact_kind ?? "DOWNSTREAM_REQUEST";
  if (!metadata) {
    return {
      artifactKind,
      status: "skipped",
      reason: "metadata-unavailable",
    };
  }
  if (
    metadata.capture_outcome !== "COMPLETE" &&
    metadata.capture_outcome !== "PARTIAL"
  ) {
    return { artifactKind, status: "skipped", reason: "capture-failed" };
  }
  if (metadata.object_state !== "PRESENT") {
    return {
      artifactKind,
      status: "skipped",
      reason: "object-not-present",
    };
  }
  if (metadata.content_encoding !== "IDENTITY") {
    return { artifactKind, status: "skipped", reason: "source-encoded" };
  }
  if (metadata.content_type !== "JSON" && metadata.content_type !== "TEXT") {
    return { artifactKind, status: "skipped", reason: "content-not-text" };
  }
  if (
    !Number.isSafeInteger(metadata.original_size_bytes) ||
    (metadata.original_size_bytes ?? -1) < 0
  ) {
    return { artifactKind, status: "skipped", reason: "size-unavailable" };
  }
  return {
    artifactKind,
    status: "readable",
    stream: {
      streamId: metadata.artifact_kind,
      artifactKind: metadata.artifact_kind,
      artifactPathKind: artifactPathKinds[metadata.artifact_kind],
      captureOutcome: metadata.capture_outcome,
      objectState: metadata.object_state,
      contentType: metadata.content_type,
      contentEncoding: metadata.content_encoding,
      expectedApplicationBytes: metadata.original_size_bytes!,
    },
  };
}

export function buildSearchStagePlan(
  artifacts: readonly RequestArtifactMetadata[],
  selection: { scope: "stage" | "all"; stage?: RequestArtifactKind },
): SearchStagePlanEntry[] {
  const byKind = new Map<RequestArtifactKind, RequestArtifactMetadata>();
  for (const artifact of artifacts) {
    if (byKind.has(artifact.artifact_kind)) {
      throw new Error("duplicate Payload artifact metadata");
    }
    byKind.set(artifact.artifact_kind, artifact);
  }
  const kinds =
    selection.scope === "stage"
      ? [selection.stage ?? "DOWNSTREAM_REQUEST"]
      : PAYLOAD_STAGE_ORDER;
  return kinds.map((artifactKind) => {
    const metadata = byKind.get(artifactKind) ?? null;
    if (!metadata) {
      return {
        artifactKind,
        status: "skipped" as const,
        reason: "metadata-unavailable" as const,
      };
    }
    return evaluateSearchStage(metadata);
  });
}
