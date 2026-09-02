import type {
  ProviderRuntimeSummary,
  TransformDiagnosticOutcome,
  TransformDiagnosticsEvaluatedWindow,
  TransformSourceDiagnosticsSignal,
} from "../../../services/types/index.ts";

export type ProviderTransformDiagnosticsState =
  | "no_traffic"
  | "not_reached"
  | "healthy"
  | "evidence_incomplete"
  | "attention";

export interface ProviderTransformDiagnosticsView {
  state: ProviderTransformDiagnosticsState;
  outcome: TransformDiagnosticOutcome | null;
  requestCount: number;
  canDrillDown: boolean;
  badgeClass: string;
}

export function providerTransformDiagnosticsView(
  signal: TransformSourceDiagnosticsSignal,
): ProviderTransformDiagnosticsView {
  if (signal.scope_request_count === 0) {
    return {
      state: "no_traffic",
      outcome: null,
      requestCount: 0,
      canDrillDown: false,
      badgeClass: "border-gray-200 bg-gray-50 text-gray-600 hover:bg-gray-50",
    };
  }
  if (signal.classified_request_count === 0) {
    return {
      state: "not_reached",
      outcome: null,
      requestCount: 0,
      canDrillDown: false,
      badgeClass: "border-gray-300 bg-white text-gray-700 hover:bg-white",
    };
  }
  if (signal.attention_request_count === 0) {
    return {
      state: "healthy",
      outcome: null,
      requestCount: 0,
      canDrillDown: false,
      badgeClass:
        "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-50",
    };
  }
  if (!signal.highest_attention_outcome) {
    throw new Error("Transform diagnostics attention signal is missing its outcome");
  }
  const evidenceIncomplete =
    signal.highest_attention_outcome === "EVIDENCE_INCOMPLETE";
  return {
    state: evidenceIncomplete ? "evidence_incomplete" : "attention",
    outcome: signal.highest_attention_outcome,
    requestCount: signal.highest_attention_request_count,
    canDrillDown: true,
    badgeClass: evidenceIncomplete
      ? "border-amber-200 bg-amber-50 text-amber-800 hover:bg-amber-50"
      : "border-orange-200 bg-orange-50 text-orange-800 hover:bg-orange-50",
  };
}

const WINDOW_DURATION_MS: Record<ProviderRuntimeSummary["window"], number> = {
  "15m": 900_000,
  "1h": 3_600_000,
  "6h": 21_600_000,
  "24h": 86_400_000,
};

export function providerTransformDiagnosticsWindow(
  summary: Pick<ProviderRuntimeSummary, "window" | "generated_at">,
): Pick<TransformDiagnosticsEvaluatedWindow, "window_start" | "window_end"> {
  const windowStart = summary.generated_at - WINDOW_DURATION_MS[summary.window];
  if (
    !Number.isSafeInteger(summary.generated_at) ||
    !Number.isSafeInteger(windowStart) ||
    windowStart < 0
  ) {
    throw new RangeError("Provider Runtime Transform window is invalid");
  }
  return { window_start: windowStart, window_end: summary.generated_at };
}
