import type {
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
  RequestRecordDetail,
} from "../../../services/types/records.ts";
import type { PayloadAnalysisMode } from "./contracts.ts";
import type { PayloadRouteStage } from "../composables/useRecordQuery.ts";
import { JSON_SINGLE_INPUT_MAX_BYTES } from "./json/tree.ts";
import { TEXT_INLINE_MAX_BYTES } from "./text/adapter.ts";

export const PAYLOAD_STAGE_DEFINITIONS = [
  { route: "downstream_request", kind: "DOWNSTREAM_REQUEST", number: 1 },
  { route: "upstream_request", kind: "UPSTREAM_REQUEST", number: 2 },
  { route: "upstream_response", kind: "UPSTREAM_RESPONSE", number: 3 },
  { route: "downstream_response", kind: "DOWNSTREAM_RESPONSE", number: 4 },
] as const satisfies readonly {
  route: PayloadRouteStage;
  kind: RequestArtifactKind;
  number: number;
}[];

export type PayloadReadEligibility =
  | "inspect-json"
  | "inspect-text"
  | "search-download"
  | "search-only"
  | "download-only"
  | "capture-failed"
  | "object-not-present"
  | "source-encoded"
  | "size-unavailable"
  | "not-formed";

export type PayloadModeUnavailableReason =
  | "metadata-unavailable"
  | "stage-unreadable"
  | "inspect-size-limit"
  | "inspect-content-type"
  | "pair-unavailable"
  | "upstream-wire-unavailable"
  | "search-query-required"
  | "no-readable-stage"
  | "response-not-streaming"
  | "events-response-only";

function contentReadable(artifact: RequestArtifactMetadata | null): boolean {
  return Boolean(
    artifact &&
      (artifact.capture_outcome === "COMPLETE" ||
        artifact.capture_outcome === "PARTIAL") &&
      artifact.object_state === "PRESENT" &&
      artifact.content_encoding === "IDENTITY" &&
      artifact.original_size_bytes != null,
  );
}

export function payloadArtifactFor(
  metadata: RequestArtifactList | null,
  kind: RequestArtifactKind,
): RequestArtifactMetadata | null {
  return metadata?.artifacts.find((entry) => entry.artifact_kind === kind) ?? null;
}

export function payloadReadEligibility(
  artifact: RequestArtifactMetadata | null,
): PayloadReadEligibility {
  if (!artifact) return "not-formed";
  if (artifact.capture_outcome === "FAILED") return "capture-failed";
  if (artifact.object_state !== "PRESENT") return "object-not-present";
  if (artifact.content_encoding !== "IDENTITY") return "source-encoded";
  if (artifact.original_size_bytes == null) return "size-unavailable";
  if (artifact.content_type === "JSON") {
    return artifact.original_size_bytes <= JSON_SINGLE_INPUT_MAX_BYTES
      ? "inspect-json"
      : "search-download";
  }
  if (artifact.content_type === "TEXT") {
    return artifact.original_size_bytes <= TEXT_INLINE_MAX_BYTES
      ? "inspect-text"
      : "search-download";
  }
  return "download-only";
}

function compareKinds(stage: PayloadRouteStage): RequestArtifactKind[] {
  return stage === "upstream_response" || stage === "downstream_response"
    ? ["UPSTREAM_RESPONSE", "DOWNSTREAM_RESPONSE"]
    : ["DOWNSTREAM_REQUEST", "UPSTREAM_REQUEST"];
}

export function payloadModeUnavailableReason(input: {
  mode: PayloadAnalysisMode;
  stage: PayloadRouteStage;
  metadata: RequestArtifactList | null;
  record: RequestRecordDetail | null;
  searchLiteral: string;
  searchScope: "stage" | "all";
  eventDirection: "upstream" | "downstream" | "both";
}): PayloadModeUnavailableReason | null {
  if (!input.metadata) return "metadata-unavailable";
  const definition = PAYLOAD_STAGE_DEFINITIONS.find(
    (entry) => entry.route === input.stage,
  )!;
  if (input.mode === "inspect") {
    const artifact = payloadArtifactFor(input.metadata, definition.kind);
    if (!contentReadable(artifact)) return "stage-unreadable";
    if (artifact!.content_type === "JSON") {
      return artifact!.original_size_bytes! <= JSON_SINGLE_INPUT_MAX_BYTES
        ? null
        : "inspect-size-limit";
    }
    if (artifact!.content_type === "TEXT") {
      return artifact!.original_size_bytes! <= TEXT_INLINE_MAX_BYTES
        ? null
        : "inspect-size-limit";
    }
    return "inspect-content-type";
  }
  if (input.mode === "compare") {
    if (!input.record?.target?.source?.upstream_protocol) {
      return "upstream-wire-unavailable";
    }
    const pair = compareKinds(input.stage).map((kind) =>
      payloadArtifactFor(input.metadata, kind),
    );
    return pair.every(
      (artifact) =>
        contentReadable(artifact) &&
        artifact!.content_type === "JSON" &&
        artifact!.original_size_bytes! <= JSON_SINGLE_INPUT_MAX_BYTES,
    )
      ? null
      : "pair-unavailable";
  }
  if (input.mode === "search") {
    if (input.searchLiteral.length === 0) return "search-query-required";
    const artifacts =
      input.searchScope === "all"
        ? PAYLOAD_STAGE_DEFINITIONS.map((entry) =>
            payloadArtifactFor(input.metadata, entry.kind),
          )
        : [payloadArtifactFor(input.metadata, definition.kind)];
    return artifacts.some(
      (artifact) =>
        contentReadable(artifact) &&
        (artifact!.content_type === "JSON" || artifact!.content_type === "TEXT"),
    )
      ? null
      : "no-readable-stage";
  }
  if (input.metadata.actual_response_mode !== "STREAMING") {
    return "response-not-streaming";
  }
  if (
    input.stage !== "upstream_response" &&
    input.stage !== "downstream_response"
  ) {
    return "events-response-only";
  }
  const kinds =
    input.eventDirection === "both"
      ? (["UPSTREAM_RESPONSE", "DOWNSTREAM_RESPONSE"] as const)
      : input.eventDirection === "upstream"
        ? (["UPSTREAM_RESPONSE"] as const)
        : (["DOWNSTREAM_RESPONSE"] as const);
  return kinds.some((kind) => {
    const artifact = payloadArtifactFor(input.metadata, kind);
    return contentReadable(artifact) && artifact!.content_type === "TEXT";
  })
    ? null
    : "no-readable-stage";
}
