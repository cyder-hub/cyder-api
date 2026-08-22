import type {
  ActualResponseMode,
  RequestArtifactKind,
  RequestArtifactMetadata,
} from "../../../../services/types/records.ts";
import type { PayloadAnalysisStreamDescriptor } from "../contracts.ts";

export type SseDirection = "upstream" | "downstream";
export type SseStageSkipReason =
  | "response-not-streaming"
  | "metadata-unavailable"
  | "capture-failed"
  | "object-not-present"
  | "source-encoded"
  | "content-not-text"
  | "size-unavailable";

export type SseStagePlanEntry =
  | {
      direction: SseDirection;
      artifactKind: RequestArtifactKind;
      status: "readable";
      stream: PayloadAnalysisStreamDescriptor;
    }
  | {
      direction: SseDirection;
      artifactKind: RequestArtifactKind;
      status: "skipped";
      reason: SseStageSkipReason;
    };

const directions = [
  ["upstream", "UPSTREAM_RESPONSE", "upstream-response"],
  ["downstream", "DOWNSTREAM_RESPONSE", "downstream-response"],
] as const;

export function buildSseStagePlan(
  artifacts: readonly RequestArtifactMetadata[],
  actualResponseMode: ActualResponseMode,
  requestedDirection: "upstream" | "downstream" | "both",
): SseStagePlanEntry[] {
  const byKind = new Map<RequestArtifactKind, RequestArtifactMetadata>();
  for (const artifact of artifacts) {
    if (byKind.has(artifact.artifact_kind)) {
      throw new Error("duplicate Payload artifact metadata");
    }
    byKind.set(artifact.artifact_kind, artifact);
  }
  return directions
    .filter(([direction]) =>
      requestedDirection === "both" ? true : requestedDirection === direction,
    )
    .map(([direction, artifactKind, artifactPathKind]) => {
      if (actualResponseMode !== "STREAMING") {
        return {
          direction,
          artifactKind,
          status: "skipped" as const,
          reason: "response-not-streaming" as const,
        };
      }
      const metadata = byKind.get(artifactKind);
      if (!metadata) {
        return {
          direction,
          artifactKind,
          status: "skipped" as const,
          reason: "metadata-unavailable" as const,
        };
      }
      let reason: SseStageSkipReason | null = null;
      if (
        metadata.capture_outcome !== "COMPLETE" &&
        metadata.capture_outcome !== "PARTIAL"
      ) {
        reason = "capture-failed";
      } else if (metadata.object_state !== "PRESENT") {
        reason = "object-not-present";
      } else if (metadata.content_encoding !== "IDENTITY") {
        reason = "source-encoded";
      } else if (metadata.content_type !== "TEXT") {
        reason = "content-not-text";
      } else if (
        !Number.isSafeInteger(metadata.original_size_bytes) ||
        (metadata.original_size_bytes ?? -1) < 0
      ) {
        reason = "size-unavailable";
      }
      if (reason) {
        return { direction, artifactKind, status: "skipped" as const, reason };
      }
      return {
        direction,
        artifactKind,
        status: "readable" as const,
        stream: {
          streamId: artifactKind,
          artifactKind,
          artifactPathKind,
          captureOutcome: metadata.capture_outcome as "COMPLETE" | "PARTIAL",
          objectState: metadata.object_state,
          contentType: metadata.content_type,
          contentEncoding: metadata.content_encoding,
          expectedApplicationBytes: metadata.original_size_bytes!,
        },
      };
    });
}
