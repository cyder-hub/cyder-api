import type {
  DownstreamProtocol,
  RequestArtifactContentEncoding,
  RequestArtifactContentType,
  RequestArtifactKind,
  RequestArtifactObjectState,
  RequestArtifactPathKind,
} from "../../../services/types/records.ts";
import { PAYLOAD_ANALYSIS_DEADLINE_MS } from "./budget.ts";

export const PAYLOAD_ANALYSIS_PROTOCOL_VERSION = 1 as const;

export type PayloadAnalysisMode = "inspect" | "compare" | "search" | "events";

export type PayloadAnalysisActionParameters =
  | {
      mode: "inspect";
      stage: RequestArtifactKind;
    }
  | {
      mode: "compare";
      pair: "request" | "response";
      leftStreamId: string;
      rightStreamId: string;
      leftWireFamily: DownstreamProtocol;
      rightWireFamily: DownstreamProtocol;
      sameWire: boolean;
      streamingResponse: boolean;
    }
  | {
      mode: "search";
      scope: "stage" | "all";
      literal: string;
      caseMode: "exact" | "ascii-insensitive";
    }
  | {
      mode: "events";
      direction: "upstream" | "downstream" | "both";
      dispatch: "all" | "dispatched" | "non-dispatched";
      event: string;
      id: string;
      data: string;
    };

export interface PayloadAnalysisStreamDescriptor {
  streamId: string;
  artifactKind: RequestArtifactKind;
  artifactPathKind: RequestArtifactPathKind;
  captureOutcome: "COMPLETE" | "PARTIAL";
  objectState: RequestArtifactObjectState;
  contentType: RequestArtifactContentType;
  contentEncoding: RequestArtifactContentEncoding;
  expectedApplicationBytes: number;
}

export interface PayloadAnalysisActionIdentity {
  actionId: string;
  generation: number;
  requestId: string;
  mode: PayloadAnalysisMode;
}

export interface PayloadAnalysisStartMessage {
  protocolVersion: typeof PAYLOAD_ANALYSIS_PROTOCOL_VERSION;
  type: "start";
  identity: PayloadAnalysisActionIdentity;
  parameters: PayloadAnalysisActionParameters;
  streams: PayloadAnalysisStreamDescriptor[];
  budget: {
    maxApplicationBytes: number;
    maxChunkBytes: number;
    remainingDeadlineMs: number;
  };
}

export interface PayloadAnalysisChunkMessage {
  protocolVersion: typeof PAYLOAD_ANALYSIS_PROTOCOL_VERSION;
  type: "chunk";
  actionId: string;
  generation: number;
  streamId: string;
  sequence: number;
  applicationByteOffset: number;
  chunk: ArrayBuffer;
}

export interface PayloadAnalysisEofMessage {
  protocolVersion: typeof PAYLOAD_ANALYSIS_PROTOCOL_VERSION;
  type: "eof";
  actionId: string;
  generation: number;
  streamId: string;
  applicationBytes: number;
  readVerified: true;
}

export type PayloadAnalysisCancelReason =
  | "superseded"
  | "user"
  | "deadline"
  | "byte-cap"
  | "transport"
  | "worker-error"
  | "request-change"
  | "tab-exit"
  | "drawer-close"
  | "auth-revoked"
  | "metadata-change"
  | "dispose";

export interface PayloadAnalysisCancelMessage {
  protocolVersion: typeof PAYLOAD_ANALYSIS_PROTOCOL_VERSION;
  type: "cancel";
  actionId: string;
  generation: number;
  reason: PayloadAnalysisCancelReason;
}

export type PayloadAnalysisWorkerInputMessage =
  | PayloadAnalysisStartMessage
  | PayloadAnalysisChunkMessage
  | PayloadAnalysisEofMessage
  | PayloadAnalysisCancelMessage;

export interface PayloadAnalysisBoundedResult {
  kind: string;
  [field: string]: unknown;
}

interface PayloadAnalysisWorkerOutputBase {
  protocolVersion: typeof PAYLOAD_ANALYSIS_PROTOCOL_VERSION;
  actionId: string;
  generation: number;
}

export interface PayloadAnalysisProgressMessage
  extends PayloadAnalysisWorkerOutputBase {
  type: "progress";
  streamId: string;
  applicationBytesProcessed: number;
  totalApplicationBytesProcessed: number;
  retainedInputBytes: number;
}

export interface PayloadAnalysisResultMessage
  extends PayloadAnalysisWorkerOutputBase {
  type: "result";
  mode: PayloadAnalysisMode;
  completion: "complete" | "truncated" | "resource-stop" | "no-result";
  stopReason: string | null;
  result: PayloadAnalysisBoundedResult;
  resources: {
    retainedInputBytes: 0;
    retainedNodes: number;
    retainedResults: number;
  };
}

export type PayloadAnalysisWorkerErrorCode =
  | "protocol"
  | "deadline"
  | "byte-cap"
  | "stream-size"
  | "analyzer";

export interface PayloadAnalysisErrorMessage
  extends PayloadAnalysisWorkerOutputBase {
  type: "error";
  code: PayloadAnalysisWorkerErrorCode;
}

export interface PayloadAnalysisCancelledMessage
  extends PayloadAnalysisWorkerOutputBase {
  type: "cancelled";
  reason: PayloadAnalysisCancelReason;
}

export type PayloadAnalysisWorkerOutputMessage =
  | PayloadAnalysisProgressMessage
  | PayloadAnalysisResultMessage
  | PayloadAnalysisErrorMessage
  | PayloadAnalysisCancelledMessage;

const modes = new Set<PayloadAnalysisMode>([
  "inspect",
  "compare",
  "search",
  "events",
]);
const artifactKinds = new Set([
  "DOWNSTREAM_REQUEST",
  "UPSTREAM_REQUEST",
  "UPSTREAM_RESPONSE",
  "DOWNSTREAM_RESPONSE",
]);
const artifactPathKinds = new Set([
  "downstream-request",
  "upstream-request",
  "upstream-response",
  "downstream-response",
]);
const wireFamilies = new Set(["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"]);
const artifactObjectStates = new Set([
  "PRESENT",
  "NOT_CREATED",
  "MISSING",
  "CORRUPT",
]);
const artifactContentTypes = new Set(["JSON", "TEXT", "BINARY", "UNKNOWN"]);
const artifactContentEncodings = new Set(["IDENTITY", "GZIP", "OTHER"]);
const cancelReasons = new Set<PayloadAnalysisCancelReason>([
  "superseded",
  "user",
  "deadline",
  "byte-cap",
  "transport",
  "worker-error",
  "request-change",
  "tab-exit",
  "drawer-close",
  "auth-revoked",
  "metadata-change",
  "dispose",
]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function isNonNegativeSafeInteger(value: unknown): value is number {
  return Number.isSafeInteger(value) && (value as number) >= 0;
}

function hasOnlyKeys(
  value: Record<string, unknown>,
  keys: readonly string[],
): boolean {
  const allowed = new Set(keys);
  return Object.keys(value).every((key) => allowed.has(key));
}

function isActionParameters(
  value: Record<string, unknown>,
  mode: PayloadAnalysisMode,
): boolean {
  if (value.mode !== mode) return false;
  if (mode === "inspect") {
    return (
      hasOnlyKeys(value, ["mode", "stage"]) &&
      artifactKinds.has(value.stage as string)
    );
  }
  if (mode === "compare") {
    return (
      hasOnlyKeys(value, [
        "mode",
        "pair",
        "leftStreamId",
        "rightStreamId",
        "leftWireFamily",
        "rightWireFamily",
        "sameWire",
        "streamingResponse",
      ]) &&
      (value.pair === "request" || value.pair === "response") &&
      typeof value.leftStreamId === "string" &&
      typeof value.rightStreamId === "string" &&
      wireFamilies.has(value.leftWireFamily as string) &&
      wireFamilies.has(value.rightWireFamily as string) &&
      typeof value.sameWire === "boolean" &&
      typeof value.streamingResponse === "boolean"
    );
  }
  if (mode === "search") {
    return (
      hasOnlyKeys(value, ["mode", "scope", "literal", "caseMode"]) &&
      (value.scope === "stage" || value.scope === "all") &&
      typeof value.literal === "string" &&
      (value.caseMode === "exact" || value.caseMode === "ascii-insensitive")
    );
  }
  return (
    hasOnlyKeys(value, [
      "mode",
      "direction",
      "dispatch",
      "event",
      "id",
      "data",
    ]) &&
    ["upstream", "downstream", "both"].includes(value.direction as string) &&
    ["all", "dispatched", "non-dispatched"].includes(
      value.dispatch as string,
    ) &&
    typeof value.event === "string" &&
    typeof value.id === "string" &&
    typeof value.data === "string"
  );
}

function containsBinary(value: unknown, seen = new Set<object>()): boolean {
  if (
    value instanceof ArrayBuffer ||
    ArrayBuffer.isView(value) ||
    (typeof Blob !== "undefined" && value instanceof Blob)
  ) {
    return true;
  }
  if (!value || typeof value !== "object") return false;
  if (seen.has(value)) return false;
  seen.add(value);
  return Object.values(value).some((entry) => containsBinary(entry, seen));
}

export function isPayloadAnalysisWorkerOutputMessage(
  value: unknown,
): value is PayloadAnalysisWorkerOutputMessage {
  if (
    !isRecord(value) ||
    value.protocolVersion !== PAYLOAD_ANALYSIS_PROTOCOL_VERSION ||
    typeof value.actionId !== "string" ||
    !isNonNegativeSafeInteger(value.generation) ||
    typeof value.type !== "string"
  ) {
    return false;
  }
  if (value.type === "progress") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "streamId",
        "applicationBytesProcessed",
        "totalApplicationBytesProcessed",
        "retainedInputBytes",
      ]) &&
      typeof value.streamId === "string" &&
      isNonNegativeSafeInteger(value.applicationBytesProcessed) &&
      isNonNegativeSafeInteger(value.totalApplicationBytesProcessed) &&
      isNonNegativeSafeInteger(value.retainedInputBytes)
    );
  }
  if (value.type === "result") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "mode",
        "completion",
        "stopReason",
        "result",
        "resources",
      ]) &&
      modes.has(value.mode as PayloadAnalysisMode) &&
      ["complete", "truncated", "resource-stop", "no-result"].includes(
        value.completion as string,
      ) &&
      (value.stopReason === null || typeof value.stopReason === "string") &&
      isRecord(value.result) &&
      typeof value.result.kind === "string" &&
      !containsBinary(value.result) &&
      isRecord(value.resources) &&
      hasOnlyKeys(value.resources, [
        "retainedInputBytes",
        "retainedNodes",
        "retainedResults",
      ]) &&
      value.resources.retainedInputBytes === 0 &&
      isNonNegativeSafeInteger(value.resources.retainedNodes) &&
      isNonNegativeSafeInteger(value.resources.retainedResults)
    );
  }
  if (value.type === "error") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "code",
      ]) &&
      ["protocol", "deadline", "byte-cap", "stream-size", "analyzer"].includes(
        value.code as string,
      )
    );
  }
  if (value.type === "cancelled") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "reason",
      ]) &&
      cancelReasons.has(value.reason as PayloadAnalysisCancelReason)
    );
  }
  return false;
}

export function isPayloadAnalysisWorkerInputMessage(
  value: unknown,
): value is PayloadAnalysisWorkerInputMessage {
  if (
    !isRecord(value) ||
    value.protocolVersion !== PAYLOAD_ANALYSIS_PROTOCOL_VERSION ||
    typeof value.type !== "string"
  ) {
    return false;
  }
  if (value.type === "start") {
    if (
      !hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "identity",
        "parameters",
        "streams",
        "budget",
      ]) ||
      !isRecord(value.identity) ||
      !hasOnlyKeys(value.identity, [
        "actionId",
        "generation",
        "requestId",
        "mode",
      ]) ||
      typeof value.identity.actionId !== "string" ||
      !isNonNegativeSafeInteger(value.identity.generation) ||
      typeof value.identity.requestId !== "string" ||
      !modes.has(value.identity.mode as PayloadAnalysisMode) ||
      !isRecord(value.parameters) ||
      !isActionParameters(
        value.parameters,
        value.identity.mode as PayloadAnalysisMode,
      ) ||
      !Array.isArray(value.streams) ||
      value.streams.length === 0 ||
      !isRecord(value.budget) ||
      !hasOnlyKeys(value.budget, [
        "maxApplicationBytes",
        "maxChunkBytes",
        "remainingDeadlineMs",
      ]) ||
      !isNonNegativeSafeInteger(value.budget.maxApplicationBytes) ||
      !isNonNegativeSafeInteger(value.budget.maxChunkBytes) ||
      typeof value.budget.remainingDeadlineMs !== "number" ||
      !Number.isFinite(value.budget.remainingDeadlineMs) ||
      value.budget.remainingDeadlineMs <= 0 ||
      value.budget.remainingDeadlineMs > PAYLOAD_ANALYSIS_DEADLINE_MS
    ) {
      return false;
    }
    return value.streams.every(
      (stream) =>
        isRecord(stream) &&
        hasOnlyKeys(stream, [
          "streamId",
          "artifactKind",
          "artifactPathKind",
          "captureOutcome",
          "objectState",
          "contentType",
          "contentEncoding",
          "expectedApplicationBytes",
        ]) &&
        typeof stream.streamId === "string" &&
        artifactKinds.has(stream.artifactKind as string) &&
        artifactPathKinds.has(stream.artifactPathKind as string) &&
        (stream.captureOutcome === "COMPLETE" ||
          stream.captureOutcome === "PARTIAL") &&
        artifactObjectStates.has(stream.objectState as string) &&
        artifactContentTypes.has(stream.contentType as string) &&
        artifactContentEncodings.has(stream.contentEncoding as string) &&
        isNonNegativeSafeInteger(stream.expectedApplicationBytes),
    );
  }
  if (
    typeof value.actionId !== "string" ||
    !isNonNegativeSafeInteger(value.generation)
  ) {
    return false;
  }
  if (value.type === "chunk") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "streamId",
        "sequence",
        "applicationByteOffset",
        "chunk",
      ]) &&
      typeof value.streamId === "string" &&
      isNonNegativeSafeInteger(value.sequence) &&
      isNonNegativeSafeInteger(value.applicationByteOffset) &&
      value.chunk instanceof ArrayBuffer
    );
  }
  if (value.type === "eof") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "streamId",
        "applicationBytes",
        "readVerified",
      ]) &&
      typeof value.streamId === "string" &&
      isNonNegativeSafeInteger(value.applicationBytes) &&
      value.readVerified === true
    );
  }
  if (value.type === "cancel") {
    return (
      hasOnlyKeys(value, [
        "protocolVersion",
        "type",
        "actionId",
        "generation",
        "reason",
      ]) &&
      cancelReasons.has(value.reason as PayloadAnalysisCancelReason)
    );
  }
  return false;
}
