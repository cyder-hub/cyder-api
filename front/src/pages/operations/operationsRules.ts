import { OPERATIONS_COST_GAPS, OPERATIONS_OWNERS, OPERATIONS_RULES, type OperationsRule, type OperationsRuleKind, type OperationsRuleParameters, type OperationsScope } from "../../services/types/operations.ts";
import type { ChannelApiId } from "../../services/types/providers.ts";

export const OPERATIONS_APIS: ChannelApiId[] = ["responses", "chat_completions", "images_generations", "images_edits", "embeddings", "messages", "generate_content", "count_tokens", "openai_chat", "openai_embeddings", "rerank"];
const integer = (value: number, min: number, max: number) => Number.isSafeInteger(value) && value >= min && value <= max;
export function operationsIdentity(value: string): boolean { return typeof value === "string" && /^[1-9]\d{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n; }
export function defaultOperationsParameters(kind: OperationsRuleKind): OperationsRuleParameters {
  switch (kind) {
    case "UPSTREAM_AVAILABILITY": case "UPSTREAM_RATE_LIMIT": return { type: "RATE", window_ms: 300000, min_samples: 10, trigger_bps: 2000, recovery_bps: 1000, hold_ms: 120000 };
    case "CREDENTIAL_AUTHENTICATION": return { type: "AUTHENTICATION", window_ms: 300000, min_failures: 3 };
    case "SLOW_RESPONSE": return { type: "LATENCY", window_ms: 300000, min_samples: 20, p95_threshold_ms: null, hold_ms: 120000 };
    case "OWNER_FAILURE": return { type: "OWNER", degraded_hold_ms: 120000, recovery_hold_ms: 300000 };
    case "PERSISTENT_BACKLOG": return { type: "BACKLOG", trigger_bps: 8000, recovery_bps: 5000, oldest_ms: 300000, hold_ms: 300000 };
    case "COST_COMPLETENESS": return { type: "COST", observation_ms: 900000, min_requests: 1 };
  }
}
export function operationsScopeType(kind: OperationsRuleKind): OperationsScope["type"] {
  return kind === "CREDENTIAL_AUTHENTICATION" ? "CREDENTIAL" : kind === "OWNER_FAILURE" || kind === "PERSISTENT_BACKLOG" ? "OWNER" : kind === "COST_COMPLETENESS" ? "COST_GAP" : "SERVICE";
}
export function validOperationsRule(rule: OperationsRule): boolean {
  if (!OPERATIONS_RULES.includes(rule.kind) || typeof rule.enabled !== "boolean" || rule.scope.type !== operationsScopeType(rule.kind) || !integer(rule.repeat_interval_ms, 60000, 86400000)) return false;
  const scope = rule.scope;
  if (scope.type === "SERVICE" && (!operationsIdentity(scope.provider_id) || !OPERATIONS_APIS.includes(scope.channel_api) || !["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS"].includes(scope.operation) || !["NOT_FORMED", "NON_STREAMING", "STREAMING"].includes(scope.response_mode))) return false;
  if (scope.type === "CREDENTIAL" && !operationsIdentity(scope.credential_id)) return false;
  if (scope.type === "OWNER" && !OPERATIONS_OWNERS.includes(scope.owner)) return false;
  if (scope.type === "COST_GAP" && !OPERATIONS_COST_GAPS.includes(scope.category)) return false;
  const p = rule.parameters, time = (n: number, zero = false) => integer(n, zero ? 0 : 30000, 86400000), samples = (n: number) => integer(n, 1, 10000), hysteresis = (trigger: number, recovery: number) => integer(trigger, 1, 10000) && integer(recovery, 1, trigger - 1);
  switch (p.type) {
    case "RATE": return ["UPSTREAM_AVAILABILITY", "UPSTREAM_RATE_LIMIT"].includes(rule.kind) && time(p.window_ms) && samples(p.min_samples) && hysteresis(p.trigger_bps, p.recovery_bps) && time(p.hold_ms, true);
    case "AUTHENTICATION": return rule.kind === "CREDENTIAL_AUTHENTICATION" && time(p.window_ms) && samples(p.min_failures);
    case "LATENCY": return rule.kind === "SLOW_RESPONSE" && time(p.window_ms) && samples(p.min_samples) && time(p.hold_ms, true) && (p.p95_threshold_ms === null ? !rule.enabled : integer(p.p95_threshold_ms, 1, 86400000));
    case "OWNER": return rule.kind === "OWNER_FAILURE" && time(p.degraded_hold_ms, true) && time(p.recovery_hold_ms);
    case "BACKLOG": return rule.kind === "PERSISTENT_BACKLOG" && hysteresis(p.trigger_bps, p.recovery_bps) && time(p.oldest_ms) && time(p.hold_ms, true);
    case "COST": return rule.kind === "COST_COMPLETENESS" && time(p.observation_ms) && samples(p.min_requests);
  }
  return false;
}
export function operationsRuleKey(rule: Pick<OperationsRule, "kind" | "scope">): string {
  const scope = rule.scope;
  return JSON.stringify([rule.kind, scope.type, ...(scope.type === "SERVICE" ? [scope.provider_id, scope.channel_api, scope.operation, scope.response_mode] : scope.type === "CREDENTIAL" ? [scope.credential_id] : scope.type === "OWNER" ? [scope.owner] : [scope.category])]);
}
export function validOperationsRules(rules: OperationsRule[]): boolean {
  return rules.length <= 500 && rules.every(validOperationsRule) && new Set(rules.map(operationsRuleKey)).size === rules.length;
}
export interface OperationsParameterField { key: string; min: number; max: number; optional?: boolean }
export function operationsParameterFields(parameters: OperationsRuleParameters): OperationsParameterField[] {
  return Object.keys(parameters).filter(key => key !== "type").map(key => ({
    key, min: key === "hold_ms" || key === "degraded_hold_ms" ? 0 : key === "window_ms" || key === "oldest_ms" || key === "observation_ms" || key === "recovery_hold_ms" ? 30000 : 1,
    max: key.endsWith("_bps") || key === "min_samples" || key === "min_failures" || key === "min_requests" ? 10000 : 86400000,
    optional: key === "p95_threshold_ms",
  }));
}
export function setOperationsParameter(parameters: OperationsRuleParameters, key: string, value: string | number): OperationsRuleParameters {
  if (!operationsParameterFields(parameters).some(field => field.key === key)) return parameters;
  const next = { ...parameters } as unknown as Record<string, unknown>;
  next[key] = value === "" ? key === "p95_threshold_ms" ? null : Number.NaN : Number(value);
  return next as unknown as OperationsRuleParameters;
}

export function retiredOperationsRule(rule: Pick<OperationsRule,"kind"|"scope">): boolean {
  const scope=rule.scope;
  return scope.type==="OWNER" && ["METRICS_RECONCILIATION","COST_ANALYSIS_RECONCILIATION"].includes(scope.owner)
    || rule.kind==="COST_COMPLETENESS" && scope.type==="COST_GAP" && ["PENDING_PROJECTION","MISSING_FX"].includes(scope.category);
}
