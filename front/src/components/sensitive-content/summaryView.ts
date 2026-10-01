import type {
  PresetId,
  SensitiveAction,
} from "../../services/types/selfSensitiveContent.ts";
import type {
  SensitiveFailureReason,
  SensitiveStatus,
} from "../../services/types/sensitiveContentSummary.ts";

const statuses: readonly string[] = [
  "NOT_APPLICABLE",
  "NOT_EVALUATED",
  "DISABLED",
  "PROVIDER_EXCLUDED",
  "EVALUATED",
  "BLOCKED",
  "FAILED",
  "CANCELLED",
];
const reasons: readonly string[] = [
  "SENSITIVE_CONTENT_BLOCKED",
  "SENSITIVE_CONTENT_RULE_CONFLICT",
  "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
  "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
  "SENSITIVE_CONTENT_POLICY_UNAVAILABLE",
  "SENSITIVE_CONTENT_BUSY",
  "SENSITIVE_CONTENT_PROCESSING_FAILED",
];
const presets: readonly string[] = [
  "private_key",
  "openai_api_key",
  "anthropic_api_key",
  "google_api_key",
  "github_token",
  "gitlab_token",
  "aws_access_key_id",
];
const counter = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const object = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);
export interface SummaryRuleView {
  kind: "EXACT" | "PRESET";
  id: string;
  presetId: PresetId | null;
  action: SensitiveAction;
  candidates: number;
  replacements: number;
}
export type SummaryView =
  | { state: "ABSENT" }
  | { state: "INVALID" }
  | {
      state: "PRESENT";
      status: SensitiveStatus | "UNMATCHED";
      policyRevision: number | null;
      candidates: number;
      replacements: number;
      mappings: number;
      restorations: number;
      failureReason: SensitiveFailureReason | null;
      rules: SummaryRuleView[];
    };
/** Project a closed set of safe values; never render an arbitrary JSON dump or
 * look up mutable policy entries to explain immutable request facts. */
export function sensitiveSummaryView(value: unknown): SummaryView {
  if (value === null || value === undefined) return { state: "ABSENT" };
  if (
    !object(value) ||
    value.schema_version !== 1 ||
    typeof value.status !== "string" ||
    !statuses.includes(value.status) ||
    ![
      value.candidates,
      value.replacements,
      value.mappings,
      value.restorations,
    ].every(counter) ||
    !(value.policy_revision === null || counter(value.policy_revision)) ||
    !(
      value.failure_reason === null ||
      (typeof value.failure_reason === "string" &&
        reasons.includes(value.failure_reason))
    ) ||
    !Array.isArray(value.rules) ||
    value.rules.length > 107
  )
    return { state: "INVALID" };
  const rules: SummaryRuleView[] = [];
  for (const rule of value.rules) {
    if (
      !object(rule) ||
      !object(rule.rule_id) ||
      typeof rule.action !== "string" ||
      !["BLOCK", "REPLACE"].includes(rule.action) ||
      !counter(rule.candidates) ||
      !counter(rule.replacements)
    )
      return { state: "INVALID" };
    const id = rule.rule_id.id;
    if (typeof id !== "string") return { state: "INVALID" };
    if (rule.rule_id.kind === "EXACT") {
      if (
        !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(
          id,
        ) ||
        id === "00000000-0000-0000-0000-000000000000"
      )
        return { state: "INVALID" };
      rules.push({
        kind: "EXACT",
        id,
        presetId: null,
        action: rule.action as SensitiveAction,
        candidates: rule.candidates,
        replacements: rule.replacements,
      });
    } else if (rule.rule_id.kind === "PRESET" && presets.includes(id)) {
      rules.push({
        kind: "PRESET",
        id,
        presetId: id as PresetId,
        action: rule.action as SensitiveAction,
        candidates: rule.candidates,
        replacements: rule.replacements,
      });
    } else return { state: "INVALID" };
  }
  return {
    state: "PRESENT",
    status:
      value.status === "EVALUATED" && value.candidates === 0
        ? "UNMATCHED"
        : (value.status as SensitiveStatus),
    policyRevision: value.policy_revision as number | null,
    candidates: value.candidates as number,
    replacements: value.replacements as number,
    mappings: value.mappings as number,
    restorations: value.restorations as number,
    failureReason: value.failure_reason as SensitiveFailureReason | null,
    rules,
  };
}
