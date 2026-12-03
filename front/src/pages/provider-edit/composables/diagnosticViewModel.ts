import type { ChannelApiDefinition, ChannelRequestOperation, DiagnosticEntryKind, DiagnosticExecutionStatus, ModelCapability, ModelDiagnosticCaseResult } from "@/services/types";

export type QuickDiagnosticEntryKind = Exclude<DiagnosticEntryKind, "MODEL_ADVANCED">;

export interface DiagnosticCaseOption {
  id: string;
  capability: ModelCapability;
  defaultSelected: boolean;
  maxRequests: number;
  images: number;
}

export const DIAGNOSTIC_CASE_OPTIONS: DiagnosticCaseOption[] = [
  { id: "CONVERSATION_TEXT_NON_STREAMING", capability: "CONVERSATION", defaultSelected: true, maxRequests: 1, images: 0 },
  { id: "CONVERSATION_TEXT_STREAMING", capability: "CONVERSATION", defaultSelected: true, maxRequests: 1, images: 0 },
  { id: "CONVERSATION_TOOL_NON_STREAMING", capability: "CONVERSATION", defaultSelected: true, maxRequests: 2, images: 0 },
  { id: "CONVERSATION_TOOL_STREAMING", capability: "CONVERSATION", defaultSelected: true, maxRequests: 2, images: 0 },
  { id: "CONVERSATION_MULTI_TURN", capability: "CONVERSATION", defaultSelected: false, maxRequests: 2, images: 0 },
  { id: "CONVERSATION_VISION", capability: "CONVERSATION", defaultSelected: false, maxRequests: 1, images: 1 },
  { id: "CONVERSATION_REASONING", capability: "CONVERSATION", defaultSelected: false, maxRequests: 1, images: 0 },
  { id: "EMBEDDING_BASIC", capability: "EMBEDDING", defaultSelected: true, maxRequests: 1, images: 0 },
  { id: "RERANK_BASIC", capability: "RERANK", defaultSelected: true, maxRequests: 1, images: 0 },
  { id: "COUNT_TOKENS_BASIC", capability: "COUNT_TOKENS", defaultSelected: true, maxRequests: 1, images: 0 },
  { id: "IMAGE_GENERATION", capability: "IMAGE_GENERATION", defaultSelected: false, maxRequests: 1, images: 1 },
  { id: "IMAGE_EDIT", capability: "IMAGE_EDIT", defaultSelected: false, maxRequests: 1, images: 2 },
  { id: "CONVERSATION_IMAGE_OUTPUT", capability: "CONVERSATION_IMAGE_OUTPUT", defaultSelected: false, maxRequests: 1, images: 1 },
  { id: "HOSTED_IMAGE_TOOL", capability: "HOSTED_IMAGE_TOOL", defaultSelected: false, maxRequests: 1, images: 1 },
];

const CASE_OPERATION: Record<ModelCapability, ChannelRequestOperation> = {
  CONVERSATION: "CONVERSATION",
  CONVERSATION_IMAGE_OUTPUT: "CONVERSATION",
  HOSTED_IMAGE_TOOL: "CONVERSATION",
  EMBEDDING: "EMBEDDING",
  RERANK: "RERANK",
  COUNT_TOKENS: "COUNT_TOKENS",
  IMAGE_GENERATION: "IMAGE_GENERATION",
  IMAGE_EDIT: "IMAGE_EDIT",
};
const STREAMING_CASES = new Set([
  "CONVERSATION_TEXT_STREAMING",
  "CONVERSATION_TOOL_STREAMING",
]);

export function availableDiagnosticCases(
  api: ChannelApiDefinition,
  capabilities: readonly ModelCapability[],
): DiagnosticCaseOption[] {
  return DIAGNOSTIC_CASE_OPTIONS.filter((item) =>
    capabilities.includes(item.capability)
    && api.operations.includes(CASE_OPERATION[item.capability])
    && (!STREAMING_CASES.has(item.id) || api.supports_streaming));
}

export function defaultDiagnosticCases(capabilities: readonly ModelCapability[]): string[] {
  return DIAGNOSTIC_CASE_OPTIONS
    .filter((item) => item.defaultSelected && capabilities.includes(item.capability))
    .map((item) => item.id);
}

export function quickDiagnosticNeedsDialog(
  kind: QuickDiagnosticEntryKind,
  needsReferenceModel: boolean,
  referenceModelCount: number,
  needsHostModel: boolean,
  hostModelCount: number,
): boolean {
  return kind === "ALL_MODELS" || kind === "ALL_CREDENTIALS"
    || (needsReferenceModel && referenceModelCount !== 1)
    || (needsHostModel && hostModelCount !== 1);
}

export function formatDiagnosticPicos(amountPicos: string, currency: string): string {
  if (!/^-?\d+$/.test(amountPicos)) return `${currency} ?`;
  const negative = amountPicos.startsWith("-");
  const digits = (negative ? amountPicos.slice(1) : amountPicos).padStart(13, "0");
  const whole = digits.slice(0, -12);
  const fraction = digits.slice(-12).replace(/0+$/, "");
  return `${currency} ${negative ? "-" : ""}${whole}${fraction ? `.${fraction}` : ""}`;
}

// These are separate observations. A received result does not prove an
// assertion passed, evidence persisted, billing completed or upstream dispatch.
export function diagnosticResultFacts(
  status: DiagnosticExecutionStatus | undefined,
  result: Partial<ModelDiagnosticCaseResult> | null | undefined,
) {
  const stage = status === "PENDING" ? "QUEUED"
    : status === "RUNNING" ? "EXECUTING"
    : status === "NOT_EXECUTED" ? "NOT_STARTED"
    : status === "NOT_APPLICABLE" ? "EXCLUDED"
    : status === "INTERRUPTED" ? "INTERRUPTED"
    : status === "SUCCEEDED" || status === "FAILED" ? "FINISHED" : "UNKNOWN";
  const receipt = result ? "RECEIVED"
    : stage === "QUEUED" || stage === "NOT_STARTED" || stage === "EXCLUDED" ? "NOT_REQUESTED"
    : stage === "EXECUTING" ? "WAITING" : "UNKNOWN";
  const costStatus = result?.cost_status ?? (receipt === "NOT_REQUESTED" ? "NOT_APPLICABLE" : "UNKNOWN");
  const assertion = result?.assertion_status;
  const requestStatuses = result?.request_statuses;
  const persistenceStatuses = result?.persistence_statuses;
  const finite = (value: unknown) => typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
  return {
    stage,
    receipt,
    // The current execute DTO has no upstream dispatch or server-stage fact.
    dispatch: "UNKNOWN" as const,
    assertion: assertion === "PASSED" || assertion === "FAILED" || assertion === "NOT_EVALUATED" ? assertion : "UNKNOWN",
    billing: result?.billing_confirmed === true ? "CONFIRMED" : result?.billing_confirmed === false ? "UNCONFIRMED" : "UNKNOWN",
    requestStatuses: Array.isArray(requestStatuses) && requestStatuses.length
      ? requestStatuses.map(value => value === "SUCCESS" || value === "ERROR" || value === "CANCELLED" ? value : "UNKNOWN") : ["UNKNOWN"],
    persistenceStatuses: Array.isArray(persistenceStatuses) && persistenceStatuses.length
      ? persistenceStatuses.map(value => ["INSERTED", "ALREADY_PERSISTED", "FAILED", "UNAVAILABLE"].includes(value) ? value : "UNKNOWN") : ["UNKNOWN"],
    requestIds: Array.isArray(result?.request_ids)
      ? [...new Set(result.request_ids.filter(value => typeof value === "string" && value.trim().length > 0))] : [],
    knownCosts: Array.isArray(result?.known_costs) ? result.known_costs
      .filter(value => typeof value?.currency === "string" && value.currency.length > 0 && typeof value.amount_picos === "string" && /^-?\d+$/.test(value.amount_picos))
      .map(value => formatDiagnosticPicos(value.amount_picos, value.currency)) : [],
    costStatus,
    costExemptions: result?.cost_exemptions ?? [],
    unknownCostRequestCount: finite(result?.unknown_cost_request_count),
    inputTokens: finite(result?.input_tokens),
    outputTokens: finite(result?.output_tokens),
    elapsedMs: finite(result?.elapsed_ms),
  };
}
