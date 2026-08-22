import type {
  PayloadAnalysisActionParameters,
  PayloadAnalysisStreamDescriptor,
} from "../contracts.ts";
import type {
  PayloadAnalyzerTerminal,
  PayloadWorkerAnalyzer,
} from "../analyzer.ts";
import {
  PAYLOAD_STAGE_ORDER,
} from "./eligibility.ts";
import {
  SEARCH_MAX_HITS,
  SEARCH_QUERY_MAX_UTF8_BYTES,
  SEARCH_SNIPPET_CONTEXT_CODE_POINTS,
  SEARCH_SNIPPET_MAX_CODE_POINTS,
  IncrementalLiteralScanner,
  SearchBodyUtf8Error,
  SearchQueryError,
  type LiteralSearchScannerResult,
} from "./literalScanner.ts";

export class SearchAnalyzerSetupError extends Error {
  constructor() {
    super("invalid literal search analyzer action");
    this.name = "SearchAnalyzerSetupError";
  }
}

interface SearchStreamState {
  descriptor: PayloadAnalysisStreamDescriptor;
  scanner: IncrementalLiteralScanner | null;
  result: LiteralSearchScannerResult | null;
  readVerified: boolean;
  occurrenceOffset: number;
}

const LIMITS = {
  queryUtf8Bytes: SEARCH_QUERY_MAX_UTF8_BYTES,
  hits: SEARCH_MAX_HITS,
  snippetCodePoints: SEARCH_SNIPPET_MAX_CODE_POINTS,
  snippetContextCodePoints: SEARCH_SNIPPET_CONTEXT_CODE_POINTS,
} as const;

function queryErrorTerminal(error: SearchQueryError): PayloadAnalyzerTerminal {
  return {
    completion: "no-result",
    stopReason: error.code,
    result: {
      kind: "text-search-error",
      code: error.code,
      approximateResultProduced: false,
      limits: LIMITS,
    },
    retainedNodes: 0,
    retainedResults: 0,
  };
}

function bodyErrorTerminal(
  streamId: string,
  readVerified: boolean,
): PayloadAnalyzerTerminal {
  return {
    completion: "no-result",
    stopReason: "invalid-utf8",
    result: {
      kind: "text-search-error",
      code: "invalid-utf8",
      streamId,
      readVerified,
      approximateResultProduced: false,
      limits: LIMITS,
    },
    retainedNodes: 0,
    retainedResults: 0,
  };
}

export function createSearchWorkerAnalyzer(
  parameters: Extract<PayloadAnalysisActionParameters, { mode: "search" }>,
  descriptors: readonly PayloadAnalysisStreamDescriptor[],
): {
  analyzer: PayloadWorkerAnalyzer;
  initialTerminal: PayloadAnalyzerTerminal | null;
} {
  if (
    (parameters.scope === "stage" && descriptors.length !== 1) ||
    descriptors.length > PAYLOAD_STAGE_ORDER.length ||
    descriptors.some(
      (descriptor, index) =>
        descriptor.objectState !== "PRESENT" ||
        descriptor.contentEncoding !== "IDENTITY" ||
        (descriptor.contentType !== "JSON" && descriptor.contentType !== "TEXT") ||
        (parameters.scope === "all" &&
          PAYLOAD_STAGE_ORDER.indexOf(descriptor.artifactKind) <=
            (index === 0
              ? -1
              : PAYLOAD_STAGE_ORDER.indexOf(descriptors[index - 1]!.artifactKind))),
    )
  ) {
    throw new SearchAnalyzerSetupError();
  }

  let initialTerminal: PayloadAnalyzerTerminal | null = null;
  try {
    new IncrementalLiteralScanner(
      parameters.literal,
      parameters.caseMode,
      SEARCH_MAX_HITS,
    ).dispose();
  } catch (cause: unknown) {
    if (cause instanceof SearchQueryError) initialTerminal = queryErrorTerminal(cause);
    else throw cause;
  }

  const streams = new Map<string, SearchStreamState>(
    descriptors.map((descriptor) => [
      descriptor.streamId,
      {
        descriptor,
        scanner: null,
        result: null,
        readVerified: false,
        occurrenceOffset: 0,
      },
    ]),
  );
  let disposed = false;
  let totalHits = 0;

  const ensureScanner = (state: SearchStreamState): IncrementalLiteralScanner => {
    if (!state.scanner) {
      state.occurrenceOffset = totalHits;
      state.scanner = new IncrementalLiteralScanner(
        parameters.literal,
        parameters.caseMode,
        SEARCH_MAX_HITS - totalHits,
      );
    }
    return state.scanner;
  };

  const dispose = (): void => {
    if (disposed) return;
    disposed = true;
    for (const state of streams.values()) {
      state.scanner?.dispose();
      state.scanner = null;
      state.result = null;
    }
    streams.clear();
    totalHits = 0;
  };

  const buildResult = (
    completion: "complete" | "truncated",
  ): PayloadAnalyzerTerminal => {
    const stageResults = [...streams.values()]
      .filter((state) => state.result)
      .map((state) => ({
        streamId: state.descriptor.streamId,
        artifactKind: state.descriptor.artifactKind,
        captureOutcome: state.descriptor.captureOutcome,
        partialEvidenceWarning: state.descriptor.captureOutcome === "PARTIAL",
        expectedApplicationBytes: state.descriptor.expectedApplicationBytes,
        scanRange: state.result!.scanRange,
        readVerified: state.readVerified,
        hits: state.result!.hits.map((hit) => ({
          ...hit,
          occurrence: state.occurrenceOffset + hit.occurrence,
        })),
      }));
    const result = {
      kind: "text-search",
      scope: parameters.scope,
      literal: parameters.literal,
      caseMode: parameters.caseMode,
      analysisComplete: completion === "complete",
      truncated: completion === "truncated",
      stopReason: completion === "truncated" ? "match-cap" : null,
      partialEvidenceWarning: stageResults.some(
        (stage) => stage.partialEvidenceWarning,
      ),
      totalHits: stageResults.reduce(
        (total, stage) => total + stage.hits.length,
        0,
      ),
      stages: stageResults,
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

  const failBody = (
    streamId: string,
    readVerified: boolean,
  ): PayloadAnalyzerTerminal => {
    const terminal = bodyErrorTerminal(streamId, readVerified);
    dispose();
    return terminal;
  };

  const analyzer: PayloadWorkerAnalyzer = {
    push(streamId, chunk) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state || state.result) throw new SearchAnalyzerSetupError();
      try {
        const scanner = ensureScanner(state);
        if (scanner.push(chunk).hitCapReached) {
          state.result = scanner.result();
          state.readVerified = false;
          totalHits += state.result.hits.length;
          return buildResult("truncated");
        }
        return null;
      } catch (cause: unknown) {
        if (cause instanceof SearchBodyUtf8Error) {
          return failBody(streamId, false);
        }
        throw cause;
      }
    },
    finishStream(streamId) {
      if (disposed) return null;
      const state = streams.get(streamId);
      if (!state || state.result) throw new SearchAnalyzerSetupError();
      try {
        state.result = ensureScanner(state).finish();
        state.readVerified = true;
        totalHits += state.result.hits.length;
      } catch (cause: unknown) {
        if (cause instanceof SearchBodyUtf8Error) {
          return failBody(streamId, true);
        }
        throw cause;
      }
      if ([...streams.values()].every((entry) => entry.result !== null)) {
        return buildResult("complete");
      }
      return null;
    },
    retainedInputBytes: () => 0,
    retainedNodeCount() {
      let count = 0;
      for (const state of streams.values()) {
        count += state.scanner?.retainedCodePoints() ?? 0;
      }
      return count;
    },
    dispose,
  };
  return { analyzer, initialTerminal };
}
