import type {
  PayloadAnalysisActionParameters,
  PayloadAnalysisStreamDescriptor,
} from "../contracts.ts";
import type {
  PayloadAnalyzerTerminal,
  PayloadWorkerAnalyzer,
} from "../analyzer.ts";

export const TEXT_INLINE_MAX_BYTES = 2 * 1024 * 1024;

export class TextAnalyzerSetupError extends Error {
  constructor() {
    super("invalid text inspect analyzer action");
    this.name = "TextAnalyzerSetupError";
  }
}

export function createTextInspectWorkerAnalyzer(
  parameters: Extract<PayloadAnalysisActionParameters, { mode: "inspect" }>,
  descriptors: readonly PayloadAnalysisStreamDescriptor[],
): {
  analyzer: PayloadWorkerAnalyzer;
  initialTerminal: PayloadAnalyzerTerminal | null;
} {
  void parameters;
  const descriptor = descriptors[0];
  if (
    descriptors.length !== 1 ||
    !descriptor ||
    descriptor.objectState !== "PRESENT" ||
    descriptor.contentType !== "TEXT" ||
    descriptor.contentEncoding !== "IDENTITY"
  ) {
    throw new TextAnalyzerSetupError();
  }
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const parts: string[] = [];
  let sourceBytes = 0;
  let sourceCodePoints = 0;
  let disposed = false;

  const dispose = (): void => {
    disposed = true;
    parts.length = 0;
    sourceBytes = 0;
    sourceCodePoints = 0;
  };
  const error = (
    code: "text-inline-limit" | "invalid-utf8",
    readVerified: boolean,
  ): PayloadAnalyzerTerminal => {
    dispose();
    return {
      completion: code === "text-inline-limit" ? "resource-stop" : "no-result",
      stopReason: code,
      result: {
        kind: "text-inspect-error",
        code,
        streamId: descriptor.streamId,
        readVerified,
        approximateResultProduced: false,
        limits: { inlineBytes: TEXT_INLINE_MAX_BYTES },
      },
      retainedNodes: 0,
      retainedResults: 0,
    };
  };
  const initialTerminal =
    descriptor.expectedApplicationBytes > TEXT_INLINE_MAX_BYTES
      ? error("text-inline-limit", false)
      : null;
  const analyzer: PayloadWorkerAnalyzer = {
    push(streamId, chunk) {
      if (disposed || streamId !== descriptor.streamId) {
        throw new TextAnalyzerSetupError();
      }
      if (sourceBytes + chunk.byteLength > TEXT_INLINE_MAX_BYTES) {
        return error("text-inline-limit", false);
      }
      sourceBytes += chunk.byteLength;
      try {
        const text = decoder.decode(new Uint8Array(chunk), { stream: true });
        parts.push(text);
        sourceCodePoints += Array.from(text).length;
        return null;
      } catch {
        return error("invalid-utf8", false);
      }
    },
    finishStream(streamId) {
      if (disposed || streamId !== descriptor.streamId) {
        throw new TextAnalyzerSetupError();
      }
      try {
        const tail = decoder.decode();
        parts.push(tail);
        sourceCodePoints += Array.from(tail).length;
      } catch {
        return error("invalid-utf8", true);
      }
      const text = parts.join("");
      const result = {
        kind: "text-inspect",
        streamId: descriptor.streamId,
        artifactKind: descriptor.artifactKind,
        captureOutcome: descriptor.captureOutcome,
        readVerified: true,
        partialEvidenceWarning: descriptor.captureOutcome === "PARTIAL",
        sourceBytes,
        sourceCodePoints,
        text,
        limits: { inlineBytes: TEXT_INLINE_MAX_BYTES },
      };
      dispose();
      return {
        completion: "complete",
        stopReason: null,
        result,
        retainedNodes: 0,
        retainedResults: 1,
      };
    },
    retainedInputBytes: () => sourceBytes,
    retainedNodeCount: () => 0,
    dispose,
  };
  return { analyzer, initialTerminal };
}
