import type {
  PayloadAnalysisActionParameters,
  PayloadAnalysisStreamDescriptor,
} from "../contracts.ts";
import type {
  PayloadAnalyzerTerminal,
  PayloadWorkerAnalyzer,
} from "../analyzer.ts";
import {
  SSE_FILTER_MAX_UTF8_BYTES,
  SSE_MAX_MATCHED_RECORDS,
  SseFilterError,
  sseRecordMatches,
  validateSseFilters,
} from "./filter.ts";
import {
  SSE_DATA_TAIL_PREVIEW_CODE_POINTS,
  SSE_EVENT_ID_PREVIEW_CODE_POINTS,
  SSE_FRAME_MAX_COUNT,
  SSE_LINE_MAX_BYTES,
  SSE_RECORD_MAX_BYTES,
  SSE_RETAINED_BUFFER_MAX_BYTES,
  IncrementalSseParser,
  SseAnalysisError,
  buildSseRecordView,
  type SseParserFinishResult,
  type SseRecordView,
} from "./parser.ts";

export class SseAnalyzerSetupError extends Error {
  constructor() {
    super("invalid SSE analyzer action");
    this.name = "SseAnalyzerSetupError";
  }
}

interface SseStreamState {
  descriptor: PayloadAnalysisStreamDescriptor;
  direction: "upstream" | "downstream";
  parser: IncrementalSseParser;
  matches: SseRecordView[];
  finish: SseParserFinishResult | null;
  readVerified: boolean;
}

const LIMITS = {
  lineBytes: SSE_LINE_MAX_BYTES,
  recordBytes: SSE_RECORD_MAX_BYTES,
  retainedBufferBytes: SSE_RETAINED_BUFFER_MAX_BYTES,
  frames: SSE_FRAME_MAX_COUNT,
  matchedRecords: SSE_MAX_MATCHED_RECORDS,
  filterUtf8Bytes: SSE_FILTER_MAX_UTF8_BYTES,
  eventIdPreviewCodePoints: SSE_EVENT_ID_PREVIEW_CODE_POINTS,
  dataTailPreviewCodePoints: SSE_DATA_TAIL_PREVIEW_CODE_POINTS,
} as const;

function errorTerminal(
  code: string,
  options: {
    streamId?: string;
    readVerified?: boolean;
    resourceStop?: boolean;
    field?: string;
  } = {},
): PayloadAnalyzerTerminal {
  return {
    completion: options.resourceStop ? "resource-stop" : "no-result",
    stopReason: code,
    result: {
      kind: "sse-analysis-error",
      code,
      field: options.field ?? null,
      streamId: options.streamId ?? null,
      readVerified: options.readVerified ?? false,
      approximateResultProduced: false,
      limits: LIMITS,
    },
    retainedNodes: 0,
    retainedResults: 0,
  };
}

function directionFor(descriptor: PayloadAnalysisStreamDescriptor) {
  if (descriptor.artifactKind === "UPSTREAM_RESPONSE") return "upstream" as const;
  if (descriptor.artifactKind === "DOWNSTREAM_RESPONSE") {
    return "downstream" as const;
  }
  throw new SseAnalyzerSetupError();
}

export function createSseWorkerAnalyzer(
  parameters: Extract<PayloadAnalysisActionParameters, { mode: "events" }>,
  descriptors: readonly PayloadAnalysisStreamDescriptor[],
): {
  analyzer: PayloadWorkerAnalyzer;
  initialTerminal: PayloadAnalyzerTerminal | null;
} {
  const directions = descriptors.map(directionFor);
  if (
    descriptors.length > 2 ||
    descriptors.some(
      (descriptor) =>
        descriptor.objectState !== "PRESENT" ||
        descriptor.contentEncoding !== "IDENTITY" ||
        descriptor.contentType !== "TEXT",
    ) ||
    (parameters.direction === "upstream" &&
      (descriptors.length !== 1 || directions[0] !== "upstream")) ||
    (parameters.direction === "downstream" &&
      (descriptors.length !== 1 || directions[0] !== "downstream")) ||
    (parameters.direction === "both" &&
      directions.some(
        (direction, index) =>
          index > 0 && direction === directions[index - 1],
      )) ||
    (parameters.direction === "both" &&
      directions.length === 2 &&
      (directions[0] !== "upstream" || directions[1] !== "downstream"))
  ) {
    throw new SseAnalyzerSetupError();
  }

  let initialTerminal: PayloadAnalyzerTerminal | null = null;
  try {
    validateSseFilters(parameters);
  } catch (cause: unknown) {
    if (cause instanceof SseFilterError) {
      initialTerminal = errorTerminal(cause.code, { field: cause.field });
    } else {
      throw cause;
    }
  }

  const streams = new Map<string, SseStreamState>(
    descriptors.map((descriptor) => [
      descriptor.streamId,
      {
        descriptor,
        direction: directionFor(descriptor),
        parser: new IncrementalSseParser(),
        matches: [],
        finish: null,
        readVerified: false,
      },
    ]),
  );
  let totalMatches = 0;
  let disposed = false;

  const dispose = (): void => {
    if (disposed) return;
    disposed = true;
    for (const state of streams.values()) {
      state.parser.dispose();
      state.matches.length = 0;
      state.finish = null;
    }
    streams.clear();
    totalMatches = 0;
  };

  const recordConsumer = (state: SseStreamState) => (record: Parameters<typeof sseRecordMatches>[0]) => {
    if (!sseRecordMatches(record, parameters)) return true;
    state.matches.push(buildSseRecordView(record));
    totalMatches += 1;
    return totalMatches < SSE_MAX_MATCHED_RECORDS;
  };

  const buildResult = (
    completion: "complete" | "truncated",
  ): PayloadAnalyzerTerminal => {
    const stages = [...streams.values()]
      .filter((state) => state.finish)
      .map((state) => ({
        streamId: state.descriptor.streamId,
        artifactKind: state.descriptor.artifactKind,
        direction: state.direction,
        captureOutcome: state.descriptor.captureOutcome,
        partialEvidenceWarning: state.descriptor.captureOutcome === "PARTIAL",
        expectedApplicationBytes: state.descriptor.expectedApplicationBytes,
        scanRange: state.finish!.scanRange,
        recordsScanned: state.finish!.recordsScanned,
        readVerified: state.readVerified,
        eofTail: state.finish!.tail,
        matches: [...state.matches],
      }));
    const result = {
      kind: "sse-events",
      direction: parameters.direction,
      filters: {
        dispatch: parameters.dispatch,
        event: parameters.event,
        id: parameters.id,
        data: parameters.data,
      },
      analysisComplete: completion === "complete",
      truncated: completion === "truncated",
      stopReason: completion === "truncated" ? "match-cap" : null,
      partialEvidenceWarning: stages.some(
        (stage) => stage.partialEvidenceWarning,
      ),
      totalMatchedRecords: stages.reduce(
        (total, stage) => total + stage.matches.length,
        0,
      ),
      stages,
      limits: LIMITS,
    };
    dispose();
    return {
      completion,
      stopReason: completion === "truncated" ? "match-cap" : null,
      result,
      retainedNodes: 0,
      retainedResults: 1,
    };
  };

  const failParser = (
    cause: SseAnalysisError,
    streamId: string,
    readVerified: boolean,
  ): PayloadAnalyzerTerminal => {
    const resourceStop = [
      "line-limit",
      "record-limit",
      "buffer-limit",
      "frame-limit",
    ].includes(cause.code);
    const terminal = errorTerminal(cause.code, {
      streamId,
      readVerified,
      resourceStop,
    });
    dispose();
    return terminal;
  };

  const analyzer: PayloadWorkerAnalyzer = {
    push(streamId, chunk) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state || state.finish) throw new SseAnalyzerSetupError();
      try {
        const progress = state.parser.push(chunk, recordConsumer(state));
        if (progress.stopped) {
          state.finish = {
            scanRange: { start: 0, end: progress.scanEnd },
            recordsScanned: state.parser.snapshot().recordsScanned,
            tail: null,
            stopped: true,
          };
          state.readVerified = false;
          return buildResult("truncated");
        }
        return null;
      } catch (cause: unknown) {
        if (cause instanceof SseAnalysisError) {
          return failParser(cause, streamId, false);
        }
        throw cause;
      }
    },
    finishStream(streamId) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state || state.finish) throw new SseAnalyzerSetupError();
      try {
        state.finish = state.parser.finish(recordConsumer(state));
        state.readVerified = true;
      } catch (cause: unknown) {
        if (cause instanceof SseAnalysisError) {
          return failParser(cause, streamId, true);
        }
        throw cause;
      }
      if (state.finish.stopped) return buildResult("truncated");
      if ([...streams.values()].every((entry) => entry.finish !== null)) {
        return buildResult("complete");
      }
      return null;
    },
    retainedInputBytes() {
      let bytes = 0;
      for (const state of streams.values()) {
        bytes += state.parser.snapshot().retainedInputBytes;
      }
      return bytes;
    },
    retainedNodeCount() {
      let records = 0;
      for (const state of streams.values()) records += state.matches.length;
      return records;
    },
    dispose,
  };
  return { analyzer, initialTerminal };
}
