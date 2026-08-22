import { reactive, ref, shallowRef } from "vue";
import type {
  RequestArtifactKind,
  RequestArtifactList,
  RequestArtifactMetadata,
  RequestRecordDetail,
} from "@/services/types";
import type {
  PayloadAnalysisActionParameters,
  PayloadAnalysisCancelReason,
  PayloadAnalysisMode,
  PayloadAnalysisProgressMessage,
  PayloadAnalysisResultMessage,
  PayloadAnalysisStreamDescriptor,
} from "../payload-analysis/contracts.ts";
import type {
  PayloadAnalysisActionOutcome,
  RunPayloadAnalysisAction,
} from "../payload-analysis/workerClient.ts";
import { buildSearchStagePlan } from "../payload-analysis/search/eligibility.ts";
import { buildSseStagePlan } from "../payload-analysis/sse/eligibility.ts";
import type { PayloadRouteStage } from "./useRecordQuery.ts";

export type PayloadAnalysisBuildError =
  | "metadata-unavailable"
  | "record-unavailable"
  | "stage-unreadable"
  | "json-required"
  | "pair-unavailable"
  | "upstream-wire-unavailable"
  | "no-readable-stage";

export interface ArtifactEvidenceIdentity {
  artifactKind: RequestArtifactKind;
  capturedAt: number;
  objectStateUpdatedAt: number;
  originalSizeBytes: number | null;
  storedSizeBytes: number | null;
  contentSha256: string | null;
  objectSha256: string | null;
  storageBackend: "LOCAL" | "S3" | null;
}

export interface PayloadAnalysisResultSlot {
  requestId: string;
  mode: PayloadAnalysisMode;
  stage: PayloadRouteStage;
  result: PayloadAnalysisResultMessage;
  parameters: PayloadAnalysisActionParameters;
  artifactIdentities: ArtifactEvidenceIdentity[];
}

export interface PayloadAnalysisClient {
  runAction(action: RunPayloadAnalysisAction): Promise<PayloadAnalysisActionOutcome>;
  cancel(reason?: PayloadAnalysisCancelReason): void;
  clearResult(mode: PayloadAnalysisMode): boolean;
  clearAllResults(): void;
  dispose(): void;
}

export interface RecordPayloadAnalysisDependencies {
  createClient: (
    onProgress: (progress: PayloadAnalysisProgressMessage) => void,
  ) => PayloadAnalysisClient;
  refreshMetadata?: () => Promise<void>;
}

export interface PayloadWorkbenchInputs {
  searchScope: "stage" | "all";
  searchLiteral: string;
  searchCaseMode: "exact" | "ascii-insensitive";
  eventDirection: "upstream" | "downstream" | "both";
  eventDispatch: "all" | "dispatched" | "non-dispatched";
  event: string;
  eventId: string;
  eventData: string;
}

export interface BuildPayloadAnalysisInput {
  requestId: string;
  mode: PayloadAnalysisMode;
  stage: PayloadRouteStage;
  metadata: RequestArtifactList | null;
  record: RequestRecordDetail | null;
  search: {
    scope: "stage" | "all";
    literal: string;
    caseMode: "exact" | "ascii-insensitive";
  };
  events: {
    direction: "upstream" | "downstream" | "both";
    dispatch: "all" | "dispatched" | "non-dispatched";
    event: string;
    id: string;
    data: string;
  };
}

export type PayloadAnalysisContextInput = Omit<
  BuildPayloadAnalysisInput,
  "requestId" | "search" | "events"
>;

export type BuildPayloadAnalysisResult =
  | {
      ok: true;
      action: RunPayloadAnalysisAction;
      artifactIdentities: ArtifactEvidenceIdentity[];
    }
  | { ok: false; reason: PayloadAnalysisBuildError };

const routeStageKinds: Record<PayloadRouteStage, RequestArtifactKind> = {
  downstream_request: "DOWNSTREAM_REQUEST",
  upstream_request: "UPSTREAM_REQUEST",
  upstream_response: "UPSTREAM_RESPONSE",
  downstream_response: "DOWNSTREAM_RESPONSE",
};

export function artifactEvidenceIdentity(
  artifact: RequestArtifactMetadata,
): ArtifactEvidenceIdentity {
  return {
    artifactKind: artifact.artifact_kind,
    capturedAt: artifact.captured_at,
    objectStateUpdatedAt: artifact.object_state_updated_at,
    originalSizeBytes: artifact.original_size_bytes,
    storedSizeBytes: artifact.stored_size_bytes,
    contentSha256: artifact.content_sha256,
    objectSha256: artifact.object_sha256,
    storageBackend: artifact.storage_backend,
  };
}

export function artifactEvidenceIdentityKey(
  identity: ArtifactEvidenceIdentity,
): string {
  return JSON.stringify([
    identity.artifactKind,
    identity.capturedAt,
    identity.objectStateUpdatedAt,
    identity.originalSizeBytes,
    identity.storedSizeBytes,
    identity.contentSha256,
    identity.objectSha256,
    identity.storageBackend,
  ]);
}

function descriptorFor(
  artifact: RequestArtifactMetadata,
): PayloadAnalysisStreamDescriptor | null {
  if (
    (artifact.capture_outcome !== "COMPLETE" &&
      artifact.capture_outcome !== "PARTIAL") ||
    artifact.object_state !== "PRESENT" ||
    artifact.original_size_bytes == null
  ) {
    return null;
  }
  const pathKinds = {
    DOWNSTREAM_REQUEST: "downstream-request",
    UPSTREAM_REQUEST: "upstream-request",
    UPSTREAM_RESPONSE: "upstream-response",
    DOWNSTREAM_RESPONSE: "downstream-response",
  } as const;
  return {
    streamId: artifact.artifact_kind,
    artifactKind: artifact.artifact_kind,
    artifactPathKind: pathKinds[artifact.artifact_kind],
    captureOutcome: artifact.capture_outcome,
    objectState: artifact.object_state,
    contentType: artifact.content_type,
    contentEncoding: artifact.content_encoding,
    expectedApplicationBytes: artifact.original_size_bytes,
  };
}

function identitiesFor(
  metadata: RequestArtifactList,
  streams: readonly PayloadAnalysisStreamDescriptor[],
): ArtifactEvidenceIdentity[] {
  const byKind = new Map(
    metadata.artifacts.map((artifact) => [artifact.artifact_kind, artifact]),
  );
  return streams.map((stream) => artifactEvidenceIdentity(byKind.get(stream.artifactKind)!));
}

function compareAction(
  input: BuildPayloadAnalysisInput,
  byKind: Map<RequestArtifactKind, RequestArtifactMetadata>,
): { parameters: PayloadAnalysisActionParameters; streams: PayloadAnalysisStreamDescriptor[] } | null {
  const responsePair =
    input.stage === "upstream_response" ||
    input.stage === "downstream_response";
  const kinds: [RequestArtifactKind, RequestArtifactKind] = responsePair
    ? ["UPSTREAM_RESPONSE", "DOWNSTREAM_RESPONSE"]
    : ["DOWNSTREAM_REQUEST", "UPSTREAM_REQUEST"];
  const streams = kinds.map((kind) => {
    const artifact = byKind.get(kind);
    return artifact ? descriptorFor(artifact) : null;
  });
  if (
    streams.some(
      (stream) =>
        !stream ||
        stream.contentType !== "JSON" ||
        stream.contentEncoding !== "IDENTITY",
    )
  ) {
    return null;
  }
  const downstreamWire = input.record!.request.downstream_protocol;
  const upstreamWire = input.record!.target?.source?.upstream_protocol;
  if (!upstreamWire) return null;
  const leftWire = responsePair ? upstreamWire : downstreamWire;
  const rightWire = responsePair ? downstreamWire : upstreamWire;
  const typedStreams = streams as PayloadAnalysisStreamDescriptor[];
  return {
    parameters: {
      mode: "compare",
      pair: responsePair ? "response" : "request",
      leftStreamId: typedStreams[0]!.streamId,
      rightStreamId: typedStreams[1]!.streamId,
      leftWireFamily: leftWire,
      rightWireFamily: rightWire,
      sameWire: leftWire === rightWire,
      streamingResponse:
        responsePair && input.metadata!.actual_response_mode === "STREAMING",
    },
    streams: typedStreams,
  };
}

export function buildPayloadAnalysisAction(
  input: BuildPayloadAnalysisInput,
): BuildPayloadAnalysisResult {
  if (!input.metadata) return { ok: false, reason: "metadata-unavailable" };
  if (!input.record) return { ok: false, reason: "record-unavailable" };
  const byKind = new Map(
    input.metadata.artifacts.map((artifact) => [artifact.artifact_kind, artifact]),
  );
  let parameters: PayloadAnalysisActionParameters;
  let streams: PayloadAnalysisStreamDescriptor[];
  if (input.mode === "inspect") {
    const artifact = byKind.get(routeStageKinds[input.stage]);
    const stream = artifact ? descriptorFor(artifact) : null;
    if (!stream) return { ok: false, reason: "stage-unreadable" };
    if (
      (stream.contentType !== "JSON" && stream.contentType !== "TEXT") ||
      stream.contentEncoding !== "IDENTITY"
    ) {
      return { ok: false, reason: "json-required" };
    }
    parameters = { mode: "inspect", stage: stream.artifactKind };
    streams = [stream];
  } else if (input.mode === "compare") {
    const pair = compareAction(input, byKind);
    if (!input.record.target?.source?.upstream_protocol) {
      return { ok: false, reason: "upstream-wire-unavailable" };
    }
    if (!pair) return { ok: false, reason: "pair-unavailable" };
    ({ parameters, streams } = pair);
  } else if (input.mode === "search") {
    const plan = buildSearchStagePlan(input.metadata.artifacts, {
      scope: input.search.scope,
      stage: routeStageKinds[input.stage],
    });
    streams = plan
      .filter((entry) => entry.status === "readable")
      .map((entry) => entry.stream);
    if (streams.length === 0) {
      return { ok: false, reason: "no-readable-stage" };
    }
    parameters = {
      mode: "search",
      scope: input.search.scope,
      literal: input.search.literal,
      caseMode: input.search.caseMode,
    };
  } else {
    const plan = buildSseStagePlan(
      input.metadata.artifacts,
      input.metadata.actual_response_mode,
      input.events.direction,
    );
    streams = plan
      .filter((entry) => entry.status === "readable")
      .map((entry) => entry.stream);
    if (streams.length === 0) {
      return { ok: false, reason: "no-readable-stage" };
    }
    parameters = { mode: "events", ...input.events };
  }
  return {
    ok: true,
    action: { requestId: input.requestId, parameters, streams },
    artifactIdentities: identitiesFor(input.metadata, streams),
  };
}

function sameIdentity(
  current: RequestArtifactMetadata | undefined,
  expected: ArtifactEvidenceIdentity,
): boolean {
  return Boolean(
    current &&
      artifactEvidenceIdentityKey(artifactEvidenceIdentity(current)) ===
        artifactEvidenceIdentityKey(expected),
  );
}

export function useRecordPayloadAnalysis(
  dependencies: RecordPayloadAnalysisDependencies,
) {
  const progress = shallowRef<PayloadAnalysisProgressMessage | null>(null);
  const active = shallowRef<{
    requestId: string;
    mode: PayloadAnalysisMode;
    startedAtMs: number;
    artifactIdentities: ArtifactEvidenceIdentity[];
  } | null>(null);
  const lastOutcome = shallowRef<PayloadAnalysisActionOutcome | null>(null);
  const buildError = ref<PayloadAnalysisBuildError | null>(null);
  const results = {
    inspect: shallowRef<PayloadAnalysisResultSlot | null>(null),
    compare: shallowRef<PayloadAnalysisResultSlot | null>(null),
    search: shallowRef<PayloadAnalysisResultSlot | null>(null),
    events: shallowRef<PayloadAnalysisResultSlot | null>(null),
  };
  const inputs = reactive<PayloadWorkbenchInputs>({
    searchScope: "stage" as "stage" | "all",
    searchLiteral: "",
    searchCaseMode: "exact" as "exact" | "ascii-insensitive",
    eventDirection: "upstream" as "upstream" | "downstream" | "both",
    eventDispatch: "all" as "all" | "dispatched" | "non-dispatched",
    event: "",
    eventId: "",
    eventData: "",
  });
  const activeRequestId = ref("");
  let actionSequence = 0;
  const client = dependencies.createClient(
    (message) => {
      if (active.value) progress.value = message;
    },
  );

  const clearInputs = (): void => {
    inputs.searchScope = "stage";
    inputs.searchLiteral = "";
    inputs.searchCaseMode = "exact";
    inputs.eventDirection = "upstream";
    inputs.eventDispatch = "all";
    inputs.event = "";
    inputs.eventId = "";
    inputs.eventData = "";
  };

  const clearResult = (mode: PayloadAnalysisMode): void => {
    client.clearResult(mode);
    results[mode].value = null;
  };

  const clearAllResults = (): void => {
    client.clearAllResults();
    for (const mode of ["inspect", "compare", "search", "events"] as const) {
      results[mode].value = null;
    }
  };

  const clearTransientStatus = (): void => {
    lastOutcome.value = null;
    buildError.value = null;
  };

  const cancel = (
    reason: PayloadAnalysisCancelReason = "user",
  ): void => {
    actionSequence += 1;
    client.cancel(reason);
    active.value = null;
    progress.value = null;
  };

  const reset = (
    reason: PayloadAnalysisCancelReason = "request-change",
  ): void => {
    cancel(reason);
    clearAllResults();
    clearInputs();
    activeRequestId.value = "";
    clearTransientStatus();
  };

  const beginRequest = (requestId: string): void => {
    if (activeRequestId.value === requestId) return;
    reset("request-change");
    activeRequestId.value = requestId;
  };

  const reconcileMetadata = (metadata: RequestArtifactList): void => {
    if (metadata.request_id !== activeRequestId.value) return;
    const byKind = new Map(
      metadata.artifacts.map((artifact) => [artifact.artifact_kind, artifact]),
    );
    if (
      active.value?.artifactIdentities.some(
        (identity) => !sameIdentity(byKind.get(identity.artifactKind), identity),
      )
    ) {
      cancel("metadata-change");
    }
    for (const mode of ["inspect", "compare", "search", "events"] as const) {
      const slot = results[mode].value;
      if (
        slot?.artifactIdentities.some(
          (identity) => !sameIdentity(byKind.get(identity.artifactKind), identity),
        )
      ) {
        clearResult(mode);
      }
    }
  };

  const buildForCurrentContext = (
    input: PayloadAnalysisContextInput,
  ): BuildPayloadAnalysisResult =>
    buildPayloadAnalysisAction({
      ...input,
      requestId: activeRequestId.value,
      search: {
        scope: inputs.searchScope,
        literal: inputs.searchLiteral,
        caseMode: inputs.searchCaseMode,
      },
      events: {
        direction: inputs.eventDirection,
        dispatch: inputs.eventDispatch,
        event: inputs.event,
        id: inputs.eventId,
        data: inputs.eventData,
      },
    });

  const resultFor = (
    input: PayloadAnalysisContextInput,
  ): PayloadAnalysisResultSlot | null => {
    const slot = results[input.mode].value;
    if (
      !slot ||
      slot.requestId !== activeRequestId.value ||
      slot.stage !== input.stage
    ) {
      return null;
    }
    const built = buildForCurrentContext(input);
    if (!built.ok) return null;
    if (
      JSON.stringify(slot.parameters) !==
        JSON.stringify(built.action.parameters) ||
      slot.artifactIdentities.length !== built.artifactIdentities.length ||
      slot.artifactIdentities.some(
        (identity, index) =>
          artifactEvidenceIdentityKey(identity) !==
          artifactEvidenceIdentityKey(built.artifactIdentities[index]!),
      )
    ) {
      return null;
    }
    return slot;
  };

  const run = async (
    input: PayloadAnalysisContextInput,
  ): Promise<PayloadAnalysisActionOutcome | null> => {
    const requestId = activeRequestId.value;
    const built = buildForCurrentContext(input);
    if (!requestId || !built.ok) {
      buildError.value = built.ok ? "record-unavailable" : built.reason;
      return null;
    }
    const sequence = ++actionSequence;
    buildError.value = null;
    lastOutcome.value = null;
    progress.value = null;
    active.value = {
      requestId,
      mode: input.mode,
      startedAtMs: Date.now(),
      artifactIdentities: built.artifactIdentities,
    };
    const outcome = await client.runAction(built.action);
    if (sequence !== actionSequence || requestId !== activeRequestId.value) {
      return outcome;
    }
    active.value = null;
    progress.value = null;
    lastOutcome.value = outcome;
    if (
      outcome.status === "completed" &&
      outcome.result.completion !== "no-result"
    ) {
      results[input.mode].value = {
        requestId,
        mode: input.mode,
        stage: input.stage,
        result: outcome.result,
        parameters: built.action.parameters,
        artifactIdentities: built.artifactIdentities,
      };
    }
    if (
      (outcome.status === "completed" && outcome.verifiedStreamIds.length > 0) ||
      (outcome.status === "error" && outcome.metadataRefreshRequired)
    ) {
      await dependencies.refreshMetadata?.();
    }
    return outcome;
  };

  return {
    activeRequestId,
    active,
    progress,
    lastOutcome,
    buildError,
    results,
    inputs,
    beginRequest,
    reconcileMetadata,
    run,
    resultFor,
    cancel,
    clearTransientStatus,
    clearResult,
    clearAllResults,
    reset,
    dispose: () => {
      reset("dispose");
      client.dispose();
    },
  };
}
