import {
  PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
  isPayloadAnalysisWorkerInputMessage,
  type PayloadAnalysisActionIdentity,
  type PayloadAnalysisCancelReason,
  type PayloadAnalysisWorkerErrorCode,
  type PayloadAnalysisWorkerInputMessage,
  type PayloadAnalysisWorkerOutputMessage,
} from "./contracts.ts";
import {
  PAYLOAD_ANALYSIS_DEADLINE_MS,
  PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES,
  PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES,
  PayloadAnalysisBudget,
} from "./budget.ts";
import {
  JsonAnalyzerSetupError,
  createJsonWorkerAnalyzer,
} from "./json/adapter.ts";
import type {
  PayloadAnalyzerTerminal,
  PayloadWorkerAnalyzer,
} from "./analyzer.ts";
import {
  SearchAnalyzerSetupError,
  createSearchWorkerAnalyzer,
} from "./search/adapter.ts";
import {
  SseAnalyzerSetupError,
  createSseWorkerAnalyzer,
} from "./sse/adapter.ts";
import {
  TextAnalyzerSetupError,
  createTextInspectWorkerAnalyzer,
} from "./text/adapter.ts";

interface WorkerProtocolTimer {
  set(callback: () => void, delayMs: number): unknown;
  clear(handle: unknown): void;
}

export interface PayloadAnalysisWorkerProtocolDependencies {
  now: () => number;
  timer: WorkerProtocolTimer;
  emit: (message: PayloadAnalysisWorkerOutputMessage) => void;
}

interface ActiveStreamState {
  expectedApplicationBytes: number;
  applicationBytes: number;
  nextSequence: number;
  eof: boolean;
}

interface ActiveWorkerAction {
  identity: PayloadAnalysisActionIdentity;
  budget: PayloadAnalysisBudget;
  streams: Map<string, ActiveStreamState>;
  timerHandle: unknown;
  totalApplicationBytes: number;
  analyzer: PayloadWorkerAnalyzer | null;
}

export interface PayloadAnalysisWorkerResourceSnapshot {
  activeAction: number;
  activeTimer: number;
  retainedInputBytes: number;
  retainedStreams: number;
  retainedNodes: number;
}

export function createPayloadAnalysisWorkerProtocolRuntime(
  dependencies: PayloadAnalysisWorkerProtocolDependencies,
) {
  let active: ActiveWorkerAction | null = null;

  const clearActive = (): void => {
    if (!active) return;
    dependencies.timer.clear(active.timerHandle);
    active.analyzer?.dispose();
    active.streams.clear();
    active = null;
  };

  const emitAnalyzerTerminal = (
    identity: PayloadAnalysisActionIdentity,
    terminal: PayloadAnalyzerTerminal,
  ): void => {
    clearActive();
    dependencies.emit({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "result",
      actionId: identity.actionId,
      generation: identity.generation,
      mode: identity.mode,
      completion: terminal.completion,
      stopReason: terminal.stopReason,
      result: terminal.result,
      resources: {
        retainedInputBytes: 0,
        retainedNodes: terminal.retainedNodes,
        retainedResults: terminal.retainedResults,
      },
    });
  };

  const emitTerminalError = (
    identity: PayloadAnalysisActionIdentity,
    code: PayloadAnalysisWorkerErrorCode,
  ): void => {
    clearActive();
    dependencies.emit({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "error",
      actionId: identity.actionId,
      generation: identity.generation,
      code,
    });
  };

  const emitCancelled = (
    identity: PayloadAnalysisActionIdentity,
    reason: PayloadAnalysisCancelReason,
  ): void => {
    clearActive();
    dependencies.emit({
      protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
      type: "cancelled",
      actionId: identity.actionId,
      generation: identity.generation,
      reason,
    });
  };

  const handleStart = (
    message: Extract<PayloadAnalysisWorkerInputMessage, { type: "start" }>,
  ): void => {
    clearActive();
    if (
      message.budget.maxChunkBytes <= 0 ||
      message.budget.maxChunkBytes > PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES ||
      message.budget.maxApplicationBytes <= 0 ||
      message.budget.maxApplicationBytes >
        PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES ||
      message.budget.remainingDeadlineMs <= 0 ||
      message.budget.remainingDeadlineMs > PAYLOAD_ANALYSIS_DEADLINE_MS
    ) {
      dependencies.emit({
        protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
        type: "error",
        actionId: message.identity.actionId,
        generation: message.identity.generation,
        code: "protocol",
      });
      return;
    }
    const streams = new Map<string, ActiveStreamState>();
    for (const stream of message.streams) {
      if (!stream.streamId || streams.has(stream.streamId)) {
        dependencies.emit({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "error",
          actionId: message.identity.actionId,
          generation: message.identity.generation,
          code: "protocol",
        });
        return;
      }
      streams.set(stream.streamId, {
        expectedApplicationBytes: stream.expectedApplicationBytes,
        applicationBytes: 0,
        nextSequence: 0,
        eof: false,
      });
    }
    const remainingMs = message.budget.remainingDeadlineMs;
    const workerStartedAtMonotonicMs = dependencies.now();
    const budget = new PayloadAnalysisBudget(
      workerStartedAtMonotonicMs,
      message.budget.maxApplicationBytes,
      remainingMs,
    );
    let analyzer: PayloadWorkerAnalyzer | null = null;
    let initialTerminal: PayloadAnalyzerTerminal | null = null;
    {
      try {
        const setup =
          message.parameters.mode === "search"
            ? createSearchWorkerAnalyzer(message.parameters, message.streams)
            : message.parameters.mode === "events"
              ? createSseWorkerAnalyzer(message.parameters, message.streams)
              : message.parameters.mode === "inspect" &&
                  message.streams[0]?.contentType === "TEXT"
                ? createTextInspectWorkerAnalyzer(
                    message.parameters,
                    message.streams,
                  )
                : createJsonWorkerAnalyzer(message.parameters, message.streams);
        analyzer = setup.analyzer;
        initialTerminal = setup.initialTerminal;
      } catch (cause: unknown) {
        dependencies.emit({
          protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
          type: "error",
          actionId: message.identity.actionId,
          generation: message.identity.generation,
          code:
            cause instanceof JsonAnalyzerSetupError ||
            cause instanceof SearchAnalyzerSetupError ||
            cause instanceof SseAnalyzerSetupError ||
            cause instanceof TextAnalyzerSetupError
              ? "protocol"
              : "analyzer",
        });
        return;
      }
    }
    const identity = { ...message.identity };
    const timerHandle = dependencies.timer.set(() => {
      if (
        active?.identity.actionId === identity.actionId &&
        active.identity.generation === identity.generation
      ) {
        emitTerminalError(identity, "deadline");
      }
    }, remainingMs);
    active = {
      identity,
      budget,
      streams,
      timerHandle,
      totalApplicationBytes: 0,
      analyzer,
    };
    if (initialTerminal) {
      emitAnalyzerTerminal(identity, initialTerminal);
    }
  };

  const actionMatches = (
    message: Exclude<PayloadAnalysisWorkerInputMessage, { type: "start" }>,
  ): boolean =>
    active?.identity.actionId === message.actionId &&
    active.identity.generation === message.generation;

  const protocolFailure = (): void => {
    if (active) emitTerminalError(active.identity, "protocol");
  };

  const handleMessage = (value: unknown): void => {
    if (!isPayloadAnalysisWorkerInputMessage(value)) {
      protocolFailure();
      return;
    }
    if (value.type === "start") {
      handleStart(value);
      return;
    }
    if (!actionMatches(value)) return;
    const current = active!;
    if (value.type === "cancel") {
      emitCancelled(current.identity, value.reason);
      return;
    }
    const stream = current.streams.get(value.streamId);
    if (!stream || stream.eof) {
      protocolFailure();
      return;
    }
    if (value.type === "chunk") {
      if (
        value.chunk.byteLength === 0 ||
        value.chunk.byteLength > PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES ||
        value.sequence !== stream.nextSequence ||
        value.applicationByteOffset !== stream.applicationBytes
      ) {
        protocolFailure();
        return;
      }
      if (
        stream.applicationBytes + value.chunk.byteLength >
        stream.expectedApplicationBytes
      ) {
        emitTerminalError(current.identity, "stream-size");
        return;
      }
      const stopReason = current.budget.reserve(
        value.chunk.byteLength,
        dependencies.now(),
      );
      if (stopReason) {
        emitTerminalError(current.identity, stopReason);
        return;
      }
      if (current.analyzer) {
        try {
          const terminal = current.analyzer.push(value.streamId, value.chunk);
          if (terminal) {
            emitAnalyzerTerminal(current.identity, terminal);
            return;
          }
        } catch {
          emitTerminalError(current.identity, "analyzer");
          return;
        }
      }
      stream.applicationBytes += value.chunk.byteLength;
      stream.nextSequence += 1;
      current.totalApplicationBytes += value.chunk.byteLength;
      dependencies.emit({
        protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
        type: "progress",
        actionId: current.identity.actionId,
        generation: current.identity.generation,
        streamId: value.streamId,
        applicationBytesProcessed: stream.applicationBytes,
        totalApplicationBytesProcessed: current.totalApplicationBytes,
        retainedInputBytes: current.analyzer?.retainedInputBytes() ?? 0,
      });
      return;
    }
    if (
      value.applicationBytes !== stream.applicationBytes ||
      value.applicationBytes !== stream.expectedApplicationBytes
    ) {
      emitTerminalError(current.identity, "stream-size");
      return;
    }
    stream.eof = true;
    if (current.analyzer) {
      try {
        const terminal = current.analyzer.finishStream(value.streamId);
        if (terminal) {
          emitAnalyzerTerminal(current.identity, terminal);
          return;
        }
      } catch {
        emitTerminalError(current.identity, "analyzer");
        return;
      }
    }
    if ([...current.streams.values()].every((entry) => entry.eof)) {
      const identity = current.identity;
      const mode = current.identity.mode;
      clearActive();
      dependencies.emit({
        protocolVersion: PAYLOAD_ANALYSIS_PROTOCOL_VERSION,
        type: "result",
        actionId: identity.actionId,
        generation: identity.generation,
        mode,
        completion: "no-result",
        stopReason: null,
        result: { kind: "analyzer-not-attached" },
        resources: {
          retainedInputBytes: 0,
          retainedNodes: 0,
          retainedResults: 0,
        },
      });
    }
  };

  const resourceSnapshot = (): PayloadAnalysisWorkerResourceSnapshot => ({
    activeAction: active ? 1 : 0,
    activeTimer: active ? 1 : 0,
    retainedInputBytes: active?.analyzer?.retainedInputBytes() ?? 0,
    retainedStreams: active?.streams.size ?? 0,
    retainedNodes: active?.analyzer?.retainedNodeCount() ?? 0,
  });

  return {
    handleMessage,
    dispose: clearActive,
    resourceSnapshot,
  };
}
