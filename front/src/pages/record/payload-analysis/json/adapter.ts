import type {
  PayloadAnalysisActionParameters,
  PayloadAnalysisStreamDescriptor,
} from "../contracts.ts";
import type {
  PayloadAnalyzerTerminal,
  PayloadWorkerAnalyzer,
} from "../analyzer.ts";
import {
  JSON_DIFF_MAX_ENTRIES,
  diffJsonTrees,
} from "./diff.ts";
import {
  JSON_MAX_DEPTH,
  JSON_MAX_NODES_PER_INPUT,
  JSON_PAIR_INPUT_MAX_BYTES,
  JSON_PATH_PREVIEW_CODE_POINTS,
  JSON_SCALAR_PREVIEW_CODE_POINTS,
  JSON_SINGLE_INPUT_MAX_BYTES,
  IncrementalJsonTreeBuilder,
  JsonAnalysisError,
  buildJsonInspectResult,
  type JsonEvidenceTree,
} from "./tree.ts";

export class JsonAnalyzerSetupError extends Error {
  constructor() {
    super("invalid JSON analyzer action");
    this.name = "JsonAnalyzerSetupError";
  }
}

interface StreamAnalysisState {
  descriptor: PayloadAnalysisStreamDescriptor;
  builder: IncrementalJsonTreeBuilder | null;
  tree: JsonEvidenceTree | null;
}

const LIMITS = {
  singleInputBytes: JSON_SINGLE_INPUT_MAX_BYTES,
  pairInputBytes: JSON_PAIR_INPUT_MAX_BYTES,
  nodesPerInput: JSON_MAX_NODES_PER_INPUT,
  depth: JSON_MAX_DEPTH,
  differences: JSON_DIFF_MAX_ENTRIES,
  pathPreviewCodePoints: JSON_PATH_PREVIEW_CODE_POINTS,
  scalarPreviewCodePoints: JSON_SCALAR_PREVIEW_CODE_POINTS,
} as const;

function errorTerminal(
  error: JsonAnalysisError,
  streamId: string | null,
  readVerified: boolean,
): PayloadAnalyzerTerminal {
  const resourceStop = [
    "byte-limit",
    "pair-byte-limit",
    "node-limit",
    "depth-limit",
  ].includes(error.code);
  return {
    completion: resourceStop ? "resource-stop" : "no-result",
    stopReason: error.code,
    result: {
      kind: "json-analysis-error",
      code: error.code,
      streamId,
      readVerified,
      path: error.path,
      approximateResultProduced: false,
      limits: LIMITS,
    },
    retainedNodes: 0,
    retainedResults: 0,
  };
}

function limitTerminal(code: "byte-limit" | "pair-byte-limit") {
  return errorTerminal(new JsonAnalysisError(code), null, false);
}

function inspectEvidence(state: StreamAnalysisState) {
  if (!state.tree) throw new JsonAnalyzerSetupError();
  return {
    streamId: state.descriptor.streamId,
    artifactKind: state.descriptor.artifactKind,
    captureOutcome: state.descriptor.captureOutcome,
    readVerified: true,
    partialEvidenceWarning: state.descriptor.captureOutcome === "PARTIAL",
    ...buildJsonInspectResult(state.tree),
  };
}

export function createJsonWorkerAnalyzer(
  parameters: Extract<PayloadAnalysisActionParameters, { mode: "inspect" | "compare" }>,
  descriptors: readonly PayloadAnalysisStreamDescriptor[],
): {
  analyzer: PayloadWorkerAnalyzer;
  initialTerminal: PayloadAnalyzerTerminal | null;
} {
  if (parameters.mode === "inspect" && descriptors.length !== 1) {
    throw new JsonAnalyzerSetupError();
  }
  if (
    descriptors.some(
      (descriptor) =>
        descriptor.objectState !== "PRESENT" ||
        descriptor.contentType !== "JSON" ||
        descriptor.contentEncoding !== "IDENTITY",
    )
  ) {
    throw new JsonAnalyzerSetupError();
  }
  if (parameters.mode === "compare") {
    const expectedIds = new Set([
      parameters.leftStreamId,
      parameters.rightStreamId,
    ]);
    if (
      expectedIds.size !== 2 ||
      descriptors.length !== 2 ||
      descriptors.some((descriptor) => !expectedIds.has(descriptor.streamId)) ||
      parameters.sameWire !==
        (parameters.leftWireFamily === parameters.rightWireFamily)
    ) {
      throw new JsonAnalyzerSetupError();
    }
  }

  let initialTerminal: PayloadAnalyzerTerminal | null = null;
  const expectedTotal = descriptors.reduce(
    (total, descriptor) => total + descriptor.expectedApplicationBytes,
    0,
  );
  if (
    parameters.mode === "compare" &&
    expectedTotal > JSON_PAIR_INPUT_MAX_BYTES
  ) {
    initialTerminal = limitTerminal("pair-byte-limit");
  } else if (
    descriptors.some(
      (descriptor) =>
        descriptor.expectedApplicationBytes > JSON_SINGLE_INPUT_MAX_BYTES,
    )
  ) {
    initialTerminal = limitTerminal("byte-limit");
  }

  const streams = new Map<string, StreamAnalysisState>(
    descriptors.map((descriptor) => [
      descriptor.streamId,
      {
        descriptor,
        builder: new IncrementalJsonTreeBuilder(),
        tree: null,
      },
    ]),
  );
  let disposed = false;
  let actualTotalBytes = 0;

  const dispose = (): void => {
    if (disposed) return;
    disposed = true;
    for (const state of streams.values()) {
      state.builder = null;
      state.tree = null;
    }
    streams.clear();
    actualTotalBytes = 0;
  };

  const retainedNodeCount = (): number => {
    let count = 0;
    for (const state of streams.values()) {
      count += state.tree?.nodes.length ?? state.builder?.retainedNodeCount ?? 0;
    }
    return count;
  };

  const finishResult = (): PayloadAnalyzerTerminal => {
    if (parameters.mode === "inspect") {
      const state = streams.values().next().value as StreamAnalysisState;
      const result = inspectEvidence(state);
      const retainedNodes = result.totalNodes;
      dispose();
      return {
        completion: "complete",
        stopReason: null,
        result,
        retainedNodes,
        retainedResults: 1,
      };
    }

    const left = streams.get(parameters.leftStreamId);
    const right = streams.get(parameters.rightStreamId);
    if (!left?.tree || !right?.tree) throw new JsonAnalyzerSetupError();
    const partialEvidenceWarning =
      left.descriptor.captureOutcome === "PARTIAL" ||
      right.descriptor.captureOutcome === "PARTIAL";
    if (!parameters.sameWire || (parameters.pair === "response" && parameters.streamingResponse)) {
      const leftInspect = inspectEvidence(left);
      const rightInspect = inspectEvidence(right);
      const retainedNodes = leftInspect.totalNodes + rightInspect.totalNodes;
      const result = {
        kind: "json-side-by-side",
        reason: !parameters.sameWire ? "cross-wire" : "streaming-response",
        pair: parameters.pair,
        leftWireFamily: parameters.leftWireFamily,
        rightWireFamily: parameters.rightWireFamily,
        diffPerformed: false,
        partialEvidenceWarning,
        left: leftInspect,
        right: rightInspect,
        limits: LIMITS,
      };
      dispose();
      return {
        completion: "complete",
        stopReason: null,
        result,
        retainedNodes,
        retainedResults: 1,
      };
    }

    const diff = diffJsonTrees(left.tree, right.tree, {
      leftPartial: left.descriptor.captureOutcome === "PARTIAL",
      rightPartial: right.descriptor.captureOutcome === "PARTIAL",
    });
    const result = {
      kind: "json-diff",
      pair: parameters.pair,
      wireFamily: parameters.leftWireFamily,
      leftStreamId: left.descriptor.streamId,
      rightStreamId: right.descriptor.streamId,
      sides: {
        left: {
          artifactKind: left.descriptor.artifactKind,
          captureOutcome: left.descriptor.captureOutcome,
          readVerified: true,
          sourceBytes: left.tree.sourceBytes,
          totalNodes: left.tree.nodes.length,
        },
        right: {
          artifactKind: right.descriptor.artifactKind,
          captureOutcome: right.descriptor.captureOutcome,
          readVerified: true,
          sourceBytes: right.tree.sourceBytes,
          totalNodes: right.tree.nodes.length,
        },
      },
      partialEvidenceWarning,
      analysisComplete: !diff.truncated,
      truncated: diff.truncated,
      differencesReturned: diff.differencesReturned,
      moreDifferencesExist: diff.moreDifferencesExist,
      differences: diff.entries,
      limits: LIMITS,
    };
    dispose();
    return {
      completion: diff.truncated ? "truncated" : "complete",
      stopReason: diff.truncated ? "diff-cap" : null,
      result,
      retainedNodes: 0,
      retainedResults: 1,
    };
  };

  const analyzer: PayloadWorkerAnalyzer = {
    push(streamId, chunk) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state?.builder || state.tree) throw new JsonAnalyzerSetupError();
      actualTotalBytes += chunk.byteLength;
      if (
        parameters.mode === "compare" &&
        actualTotalBytes > JSON_PAIR_INPUT_MAX_BYTES
      ) {
        const terminal = limitTerminal("pair-byte-limit");
        dispose();
        return terminal;
      }
      try {
        state.builder.push(chunk);
        return null;
      } catch (cause: unknown) {
        if (!(cause instanceof JsonAnalysisError)) throw cause;
        const terminal = errorTerminal(cause, streamId, false);
        dispose();
        return terminal;
      }
    },
    finishStream(streamId) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state?.builder || state.tree) throw new JsonAnalyzerSetupError();
      try {
        state.tree = state.builder.finish();
        state.builder = null;
      } catch (cause: unknown) {
        if (!(cause instanceof JsonAnalysisError)) throw cause;
        const terminal = errorTerminal(cause, streamId, true);
        dispose();
        return terminal;
      }
      if ([...streams.values()].every((entry) => entry.tree !== null)) {
        return finishResult();
      }
      return null;
    },
    retainedInputBytes: () => 0,
    retainedNodeCount,
    dispose,
  };
  return { analyzer, initialTerminal };
}
