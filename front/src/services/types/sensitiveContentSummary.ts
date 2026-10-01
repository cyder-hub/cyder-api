import type { SensitiveRuleSummary } from "./selfSensitiveContent";

export type SensitiveStatus =
  | "NOT_APPLICABLE"
  | "NOT_EVALUATED"
  | "DISABLED"
  | "PROVIDER_EXCLUDED"
  | "EVALUATED"
  | "BLOCKED"
  | "FAILED"
  | "CANCELLED";
export type SensitiveFailureReason =
  | "SENSITIVE_CONTENT_BLOCKED"
  | "SENSITIVE_CONTENT_RULE_CONFLICT"
  | "SENSITIVE_CONTENT_REPLACEMENT_COLLISION"
  | "SENSITIVE_CONTENT_LIMIT_EXCEEDED"
  | "SENSITIVE_CONTENT_POLICY_UNAVAILABLE"
  | "SENSITIVE_CONTENT_BUSY"
  | "SENSITIVE_CONTENT_PROCESSING_FAILED";
/** Immutable request facts. No policy text or replacement marker belongs here. */
export interface SensitiveContentSummaryV1 {
  schema_version: 1;
  request_id: string;
  user_id: number;
  provider_id: number | null;
  policy_revision: number | null;
  catalog_version: number;
  status: SensitiveStatus;
  candidates: number;
  replacements: number;
  mappings: number;
  restorations: number;
  failure_reason: SensitiveFailureReason | null;
  rules: SensitiveRuleSummary[];
}
