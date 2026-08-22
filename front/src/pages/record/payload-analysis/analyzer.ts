import type { PayloadAnalysisBoundedResult } from "./contracts.ts";

export interface PayloadAnalyzerTerminal {
  completion: "complete" | "truncated" | "resource-stop" | "no-result";
  stopReason: string | null;
  result: PayloadAnalysisBoundedResult;
  retainedNodes: number;
  retainedResults: number;
}

export interface PayloadWorkerAnalyzer {
  push(streamId: string, chunk: ArrayBuffer): PayloadAnalyzerTerminal | null;
  finishStream(streamId: string): PayloadAnalyzerTerminal | null;
  retainedInputBytes(): number;
  retainedNodeCount(): number;
  dispose(): void;
}
