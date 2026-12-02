import type {
  ManagerArtifactReadResult,
  ReadManagerArtifactOptions,
} from "../../../services/managerArtifactTransport.ts";
import {
  PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
  isPayloadAnalysisWorkerOutputMessage,
  type PayloadAnalysisActionParameters,
  type PayloadAnalysisCancelReason,
  type PayloadAnalysisMode,
  type PayloadAnalysisProgressMessage,
  type PayloadAnalysisResultMessage,
  type PayloadAnalysisStreamDescriptor,
  type PayloadAnalysisWorkerInputMessage,
} from "./contracts.ts";
import {
  PAYLOAD_ANALYSIS_DEADLINE_MS,
  PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES,
  PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES,
  PayloadAnalysisBudget,
} from "./budget.ts";
import type {
  PayloadAnalysisCapabilityResult,
  PayloadAnalysisUnsupportedReason,
} from "./capabilities.ts";

export interface PayloadAnalysisWorkerLike {
  postMessage(
    message: PayloadAnalysisWorkerInputMessage,
    transfer?: Transferable[],
  ): void;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent<unknown>) => void,
  ): void;
  addEventListener(
    type: "error" | "messageerror",
    listener: (event: Event) => void,
  ): void;
  removeEventListener?(
    type: "message",
    listener: (event: MessageEvent<unknown>) => void,
  ): void;
  removeEventListener?(
    type: "error" | "messageerror",
    listener: (event: Event) => void,
  ): void;
  terminate(): void;
}

export interface RunPayloadAnalysisAction {
  requestId: string;
  parameters: PayloadAnalysisActionParameters;
  streams: PayloadAnalysisStreamDescriptor[];
}

export interface StoredPayloadAnalysisResult {
  requestId: string;
  actionId: string;
  generation: number;
  mode: PayloadAnalysisMode;
  message: PayloadAnalysisResultMessage;
}

interface PayloadAnalysisOutcomeBase {
  requestId: string;
  mode: PayloadAnalysisMode;
  actionId: string;
  generation: number;
  startedAtMonotonicMs: number;
  finishedAtMonotonicMs: number;
  applicationBytesRead: number;
  verifiedStreamIds: string[];
}

export type PayloadAnalysisActionOutcome =
  | (PayloadAnalysisOutcomeBase & {
      status: "completed";
      result: PayloadAnalysisResultMessage;
    })
  | (PayloadAnalysisOutcomeBase & {
      status: "unsupported";
      unsupportedReason: PayloadAnalysisUnsupportedReason;
    })
  | (PayloadAnalysisOutcomeBase & {
      status: "cancelled";
      cancelReason: PayloadAnalysisCancelReason;
    })
  | (PayloadAnalysisOutcomeBase & {
      status: "deadline" | "resource-stop";
      stopReason: string;
    })
  | (PayloadAnalysisOutcomeBase & {
      status: "error";
      errorKind: "worker" | "transport" | "protocol";
      metadataRefreshRequired: boolean;
      transportErrorKind?: string | null;
      transportErrorCode?: number | null;
    });

export interface PayloadAnalysisClientResourceSnapshot {
  activeReader: number;
  activeWorker: number;
  activeTimer: number;
  activeController: number;
  queuedChunks: number;
  retainedResults: number;
}

interface PayloadAnalysisTimer {
  set(callback: () => void, delayMs: number): unknown;
  clear(handle: unknown): void;
}

export interface PayloadAnalysisWorkerClientDependencies {
  now: () => number;
  timer: PayloadAnalysisTimer;
  capabilities: () => PayloadAnalysisCapabilityResult;
  createWorker: () => PayloadAnalysisWorkerLike;
  readArtifact: (
    options: ReadManagerArtifactOptions,
  ) => Promise<ManagerArtifactReadResult>;
  onProgress?: (progress: PayloadAnalysisProgressMessage) => void;
  limits?: {
    maxApplicationBytes?: number;
    deadlineMs?: number;
  };
}

interface ActiveAction {
  requestId: string;
  mode: PayloadAnalysisMode;
  actionId: string;
  generation: number;
  startedAtMonotonicMs: number;
  budget: PayloadAnalysisBudget;
  controller: AbortController;
  worker: PayloadAnalysisWorkerLike;
  timerHandle: unknown;
  readerActive: boolean;
  settling: boolean;
  applicationBytesRead: number;
  verifiedStreamIds: string[];
  pendingChunkAck: {
    streamId: string;
    applicationBytesProcessed: number;
    totalApplicationBytesProcessed: number;
    resolve: () => void;
  } | null;
  resolve: (outcome: PayloadAnalysisActionOutcome) => void;
  messageListener: (event: MessageEvent<unknown>) => void;
  errorListener: (event: Event) => void;
}

function transportNeedsMetadataRefresh(cause: unknown): boolean {
  return Boolean(
    cause &&
      typeof cause === "object" &&
      "metadataRefreshRequired" in cause &&
      cause.metadataRefreshRequired === true,
  );
}

function transportErrorEvidence(cause: unknown): {
  transportErrorKind: string | null;
  transportErrorCode: number | null;
} {
  if (!cause || typeof cause !== "object") {
    return { transportErrorKind: null, transportErrorCode: null };
  }
  return {
    transportErrorKind:
      "kind" in cause && typeof cause.kind === "string" ? cause.kind : null,
    transportErrorCode:
      "code" in cause && typeof cause.code === "number" ? cause.code : null,
  };
}

function validateAction(action: RunPayloadAnalysisAction): void {
  if (
    !action.requestId ||
    action.parameters.mode === undefined ||
    action.streams.length === 0 ||
    new Set(action.streams.map((stream) => stream.streamId)).size !==
      action.streams.length ||
    action.streams.some(
      (stream) =>
        !stream.streamId ||
        !Number.isSafeInteger(stream.expectedApplicationBytes) ||
        stream.expectedApplicationBytes < 0,
    )
  ) {
    throw new Error("invalid Payload analysis action");
  }
}

export function createPayloadAnalysisWorkerClient(
  dependencies: PayloadAnalysisWorkerClientDependencies,
) {
  const maxApplicationBytes =
    dependencies.limits?.maxApplicationBytes ??
    PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES;
  const deadlineMs =
    dependencies.limits?.deadlineMs ?? PAYLOAD_ANALYSIS_DEADLINE_MS;
  if (
    !Number.isSafeInteger(maxApplicationBytes) ||
    maxApplicationBytes <= 0 ||
    maxApplicationBytes > PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES ||
    !Number.isFinite(deadlineMs) ||
    deadlineMs <= 0 ||
    deadlineMs > PAYLOAD_ANALYSIS_DEADLINE_MS
  ) {
    throw new Error("invalid Payload analysis client limits");
  }
  let generation = 0;
  let actionSequence = 0;
  let active: ActiveAction | null = null;
  const resultSlots = new Map<PayloadAnalysisMode, StoredPayloadAnalysisResult>();

  const outcomeBase = (action: ActiveAction): PayloadAnalysisOutcomeBase => ({
    requestId: action.requestId,
    mode: action.mode,
    actionId: action.actionId,
    generation: action.generation,
    startedAtMonotonicMs: action.startedAtMonotonicMs,
    finishedAtMonotonicMs: dependencies.now(),
    applicationBytesRead: action.applicationBytesRead,
    verifiedStreamIds: [...action.verifiedStreamIds],
  });

  const removeWorkerListeners = (action: ActiveAction): void => {
    action.worker.removeEventListener?.("message", action.messageListener);
    action.worker.removeEventListener?.("error", action.errorListener);
    action.worker.removeEventListener?.("messageerror", action.errorListener);
  };

  const settle = (
    action: ActiveAction,
    outcome: PayloadAnalysisActionOutcome,
  ): void => {
    if (active !== action) return;
    dependencies.timer.clear(action.timerHandle);
    action.controller.abort();
    action.readerActive = false;
    action.pendingChunkAck?.resolve();
    action.pendingChunkAck = null;
    removeWorkerListeners(action);
    action.worker.terminate();
    active = null;
    action.resolve(outcome);
  };

  const postCancel = (
    action: ActiveAction,
    reason: PayloadAnalysisCancelReason,
  ): void => {
    try {
      action.worker.postMessage({
        protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
        type: "cancel",
        actionId: action.actionId,
        generation: action.generation,
        reason,
      });
    } catch {
      // Termination below is the authoritative cancellation boundary.
    }
  };

  const cancelActive = (reason: PayloadAnalysisCancelReason): void => {
    const action = active;
    if (!action) return;
    action.settling = true;
    postCancel(action, reason);
    settle(action, {
      ...outcomeBase(action),
      status: "cancelled",
      cancelReason: reason,
    });
  };

  const finishStopped = (
    action: ActiveAction,
    reason: "deadline" | "byte-cap",
  ): void => {
    action.settling = true;
    postCancel(action, reason);
    settle(action, {
      ...outcomeBase(action),
      status: reason === "deadline" ? "deadline" : "resource-stop",
      stopReason: reason,
    });
  };

  const finishError = (
    action: ActiveAction,
    errorKind: "worker" | "transport" | "protocol",
    metadataRefreshRequired = false,
    transportEvidence: {
      transportErrorKind: string | null;
      transportErrorCode: number | null;
    } = { transportErrorKind: null, transportErrorCode: null },
  ): void => {
    action.settling = true;
    postCancel(
      action,
      errorKind === "transport" ? "transport" : "worker-error",
    );
    settle(action, {
      ...outcomeBase(action),
      status: "error",
      errorKind,
      metadataRefreshRequired,
      ...transportEvidence,
    });
  };

  const handleWorkerMessage = (
    action: ActiveAction,
    value: unknown,
  ): void => {
    if (active !== action || action.settling) return;
    if (!isPayloadAnalysisWorkerOutputMessage(value)) {
      finishError(action, "protocol");
      return;
    }
    if (
      value.actionId !== action.actionId ||
      value.generation !== action.generation
    ) {
      return;
    }
    if (value.type === "progress") {
      const pendingAck = action.pendingChunkAck;
      if (
        !pendingAck ||
        value.streamId !== pendingAck.streamId ||
        value.applicationBytesProcessed !==
          pendingAck.applicationBytesProcessed ||
        value.totalApplicationBytesProcessed !==
          pendingAck.totalApplicationBytesProcessed
      ) {
        finishError(action, "protocol");
        return;
      }
      action.pendingChunkAck = null;
      pendingAck.resolve();
      dependencies.onProgress?.(value);
      return;
    }
    if (value.type === "cancelled") {
      settle(action, {
        ...outcomeBase(action),
        status: "cancelled",
        cancelReason: value.reason,
      });
      return;
    }
    if (value.type === "error") {
      if (value.code === "deadline" || value.code === "byte-cap") {
        finishStopped(action, value.code);
      } else {
        finishError(
          action,
          value.code === "protocol" ? "protocol" : "worker",
        );
      }
      return;
    }
    if (value.mode !== action.mode) {
      finishError(action, "protocol");
      return;
    }
    if (value.completion !== "no-result") {
      resultSlots.set(action.mode, {
        requestId: action.requestId,
        actionId: action.actionId,
        generation: action.generation,
        mode: action.mode,
        message: value,
      });
    }
    settle(action, {
      ...outcomeBase(action),
      status: "completed",
      result: value,
    });
  };

  const executeReads = async (
    action: ActiveAction,
    streams: PayloadAnalysisStreamDescriptor[],
  ): Promise<void> => {
    for (const stream of streams) {
      if (active !== action) return;
      let sequence = 0;
      let applicationByteOffset = 0;
      action.readerActive = true;
      let result: ManagerArtifactReadResult;
      try {
        result = await dependencies.readArtifact({
          requestId: action.requestId,
          artifactKind: stream.artifactPathKind,
          expectedApplicationBytes: stream.expectedApplicationBytes,
          signal: action.controller.signal,
          onChunk: async (chunk) => {
            if (active !== action || action.controller.signal.aborted) {
              return { type: "stop", reason: "cancelled" };
            }
            const chunkBytes = chunk.byteLength;
            if (
              chunkBytes === 0 ||
              chunkBytes > PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES
            ) {
              finishError(action, "protocol");
              return { type: "stop", reason: "invalid-chunk" };
            }
            const stopReason = action.budget.reserve(
              chunkBytes,
              dependencies.now(),
            );
            if (stopReason) {
              finishStopped(action, stopReason);
              return { type: "stop", reason: stopReason };
            }
            action.applicationBytesRead += chunkBytes;
            const message: PayloadAnalysisWorkerInputMessage = {
              protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
              type: "chunk",
              actionId: action.actionId,
              generation: action.generation,
              streamId: stream.streamId,
              sequence,
              applicationByteOffset,
              chunk,
            };
            let acknowledgeChunk!: () => void;
            const chunkAcknowledged = new Promise<void>((resolve) => {
              acknowledgeChunk = resolve;
            });
            action.pendingChunkAck = {
              streamId: stream.streamId,
              applicationBytesProcessed: applicationByteOffset + chunkBytes,
              totalApplicationBytesProcessed: action.applicationBytesRead,
              resolve: acknowledgeChunk,
            };
            try {
              action.worker.postMessage(message, [chunk]);
            } catch {
              action.pendingChunkAck = null;
              acknowledgeChunk();
              finishError(action, "worker");
              return { type: "stop", reason: "worker-transfer" };
            }
            applicationByteOffset += chunkBytes;
            sequence += 1;
            await chunkAcknowledged;
            if (active !== action || action.controller.signal.aborted) {
              return { type: "stop", reason: "cancelled" };
            }
            return { type: "continue" };
          },
        });
      } catch (cause: unknown) {
        action.readerActive = false;
        if (active !== action) return;
        finishError(
          action,
          "transport",
          transportNeedsMetadataRefresh(cause),
          transportErrorEvidence(cause),
        );
        return;
      }
      action.readerActive = false;
      if (active !== action) return;
      if (result.completion === "cancelled") {
        cancelActive("user");
        return;
      }
      if (result.completion === "controlled-stop") {
        const reason =
          result.stopReason === "deadline" ? "deadline" : "byte-cap";
        finishStopped(action, reason);
        return;
      }
      action.verifiedStreamIds.push(stream.streamId);
      try {
        action.worker.postMessage({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "eof",
          actionId: action.actionId,
          generation: action.generation,
          streamId: stream.streamId,
          applicationBytes: result.applicationBytesRead,
          readVerified: true,
        });
      } catch {
        finishError(action, "worker");
        return;
      }
    }
  };

  const runAction = (
    request: RunPayloadAnalysisAction,
  ): Promise<PayloadAnalysisActionOutcome> => {
    const startedAtMonotonicMs = dependencies.now();
    validateAction(request);
    cancelActive("superseded");
    const currentGeneration = ++generation;
    const actionId = `payload-action-${currentGeneration}-${++actionSequence}`;
    const mode = request.parameters.mode;
    const capability = dependencies.capabilities();
    if (!capability.supported) {
      const finishedAtMonotonicMs = dependencies.now();
      return Promise.resolve({
        requestId: request.requestId,
        mode,
        actionId,
        generation: currentGeneration,
        startedAtMonotonicMs,
        finishedAtMonotonicMs,
        applicationBytesRead: 0,
        verifiedStreamIds: [],
        status: "unsupported",
        unsupportedReason: capability.reason,
      });
    }

    const budget = new PayloadAnalysisBudget(
      startedAtMonotonicMs,
      maxApplicationBytes,
      deadlineMs,
    );
    let worker: PayloadAnalysisWorkerLike;
    try {
      worker = dependencies.createWorker();
    } catch {
      const finishedAtMonotonicMs = dependencies.now();
      return Promise.resolve({
        requestId: request.requestId,
        mode,
        actionId,
        generation: currentGeneration,
        startedAtMonotonicMs,
        finishedAtMonotonicMs,
        applicationBytesRead: 0,
        verifiedStreamIds: [],
        status: "error",
        errorKind: "worker",
        metadataRefreshRequired: false,
      });
    }

    return new Promise<PayloadAnalysisActionOutcome>((resolve) => {
      const controller = new AbortController();
      const action = {} as ActiveAction;
      const messageListener = (event: MessageEvent<unknown>) =>
        handleWorkerMessage(action, event.data);
      const errorListener = () => finishError(action, "worker");
      Object.assign(action, {
        requestId: request.requestId,
        mode,
        actionId,
        generation: currentGeneration,
        startedAtMonotonicMs,
        budget,
        controller,
        worker,
        timerHandle: null,
        readerActive: false,
        settling: false,
        applicationBytesRead: 0,
        verifiedStreamIds: [],
        pendingChunkAck: null,
        resolve,
        messageListener,
        errorListener,
      } satisfies ActiveAction);
      active = action;
      worker.addEventListener("message", messageListener);
      worker.addEventListener("error", errorListener);
      worker.addEventListener("messageerror", errorListener);
      const remainingMs = budget.remainingDeadlineMs(dependencies.now());
      if (remainingMs === 0) {
        finishStopped(action, "deadline");
        return;
      }
      action.timerHandle = dependencies.timer.set(
        () => {
          if (active === action) finishStopped(action, "deadline");
        },
        remainingMs,
      );
      try {
        worker.postMessage({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "start",
          identity: {
            actionId,
            generation: currentGeneration,
            requestId: request.requestId,
            mode,
          },
          parameters: request.parameters,
          streams: request.streams.map((stream) => ({ ...stream })),
          budget: {
            maxApplicationBytes,
            maxChunkBytes: PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES,
            // performance.now() time origins are realm-local. Preserve the
            // click-started main-thread deadline by transferring only its
            // remaining duration; the Worker rebuilds its own monotonic gate.
            remainingDeadlineMs: remainingMs,
          },
        });
      } catch {
        finishError(action, "worker");
        return;
      }
      void executeReads(action, request.streams);
    });
  };

  const resourceSnapshot = (): PayloadAnalysisClientResourceSnapshot => ({
    activeReader: active?.readerActive ? 1 : 0,
    activeWorker: active ? 1 : 0,
    activeTimer: active ? 1 : 0,
    activeController: active ? 1 : 0,
    queuedChunks: active?.pendingChunkAck ? 1 : 0,
    retainedResults: resultSlots.size,
  });

  return {
    runAction,
    cancel: (reason: PayloadAnalysisCancelReason = "user") =>
      cancelActive(reason),
    getResult: (mode: PayloadAnalysisMode) => resultSlots.get(mode) ?? null,
    clearResult: (mode: PayloadAnalysisMode) => resultSlots.delete(mode),
    clearAllResults: () => resultSlots.clear(),
    resourceSnapshot,
    dispose: () => {
      cancelActive("dispose");
      resultSlots.clear();
    },
  };
}
