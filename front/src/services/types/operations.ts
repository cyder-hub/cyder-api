import type { ChannelApiId, ChannelRequestOperation } from "./providers.ts";
import type { ActualResponseMode } from "./records.ts";

export const OPERATIONS_RULES = ["UPSTREAM_AVAILABILITY", "UPSTREAM_RATE_LIMIT", "CREDENTIAL_AUTHENTICATION", "SLOW_RESPONSE", "OWNER_FAILURE", "PERSISTENT_BACKLOG", "COST_COMPLETENESS"] as const;
export type OperationsRuleKind = typeof OPERATIONS_RULES[number];
export const OPERATIONS_OWNERS = ["REQUEST_EVIDENCE_PERSISTENCE", "REQUEST_EVIDENCE_POST_COMMIT", "REQUEST_ARTIFACT_WRITER", "REQUEST_ARTIFACT_RECONCILER", "CATALOG_MEMORY_CACHE_CLEANUP", "METRICS_RECONCILIATION", "COST_ANALYSIS_RECONCILIATION", "FX_RATE_REFRESH", "CREDIT_REPLENISHMENT", "CREDIT_RUNTIME_RECONCILIATION", "MANAGER_SESSION_CLEANUP", "OPS_EVENT_EVALUATION", "OPS_NOTIFICATION_DELIVERY", "DATABASE_RUNTIME", "ARTIFACT_STORAGE"] as const;
export type OperationsOwner = typeof OPERATIONS_OWNERS[number];
export const OPERATIONS_COST_GAPS = ["MISSING_PRICE", "UNKNOWN_USAGE", "MISSING_FX", "PENDING_SETTLEMENT", "PENDING_PROJECTION"] as const;
export type OperationsScope =
  | { type: "SERVICE"; provider_id: string; channel_api: ChannelApiId; operation: ChannelRequestOperation; response_mode: ActualResponseMode }
  | { type: "CREDENTIAL"; credential_id: string }
  | { type: "OWNER"; owner: OperationsOwner }
  | { type: "COST_GAP"; category: typeof OPERATIONS_COST_GAPS[number] };
export type OperationsRuleParameters =
  | { type: "RATE"; window_ms: number; min_samples: number; trigger_bps: number; recovery_bps: number; hold_ms: number }
  | { type: "AUTHENTICATION"; window_ms: number; min_failures: number }
  | { type: "LATENCY"; window_ms: number; min_samples: number; p95_threshold_ms: number | null; hold_ms: number }
  | { type: "OWNER"; degraded_hold_ms: number; recovery_hold_ms: number }
  | { type: "BACKLOG"; trigger_bps: number; recovery_bps: number; oldest_ms: number; hold_ms: number }
  | { type: "COST"; observation_ms: number; min_requests: number };
export interface OperationsRule { kind: OperationsRuleKind; scope: OperationsScope; enabled: boolean; parameters: OperationsRuleParameters; repeat_interval_ms: number }
export type OperationsSmtpSecurity = "SMTPS" | "REQUIRED_STARTTLS";
export interface OperationsSmtpInput { enabled: boolean; host: string; port: number; security: OperationsSmtpSecurity; sender: string; recipients: string[] }
export interface OperationsSmtp extends OperationsSmtpInput { username_configured: boolean; password_configured: boolean }
export interface OperationsSettings {
  revision: number;
  webhook: { enabled: boolean; endpoint_configured: boolean; signing_key_configured: boolean };
  smtp: OperationsSmtp | null;
  rules: OperationsRule[];
  updated_at_ms: number;
}
export type OperationsSecretUpdate = { action: "KEEP" } | { action: "CLEAR" } | { action: "REPLACE"; value: string };
export const OPERATIONS_SECRET_FIELDS = ["webhook_url", "webhook_signing_key", "smtp_username", "smtp_password"] as const;
export type OperationsSecretField = typeof OPERATIONS_SECRET_FIELDS[number];
export interface OperationsSettingsUpdate {
  expected_revision: number; webhook_enabled: boolean; smtp: OperationsSmtpInput | null; rules: OperationsRule[];
  webhook_url: OperationsSecretUpdate; webhook_signing_key: OperationsSecretUpdate; smtp_username: OperationsSecretUpdate; smtp_password: OperationsSecretUpdate;
}
export const OPERATIONS_SUPPRESSIONS = ["SILENCED", "UNCONFIGURED", "DISABLED", "BACKPRESSURE", "RECURSIVE_DELIVERY_FAILURE"] as const;
export interface OperationsAdmission { notification_id: string; queued: boolean; reason: typeof OPERATIONS_SUPPRESSIONS[number] | null }
export interface OperationsTestInput { expected_revision: number; request_id: string }
export interface OperationsTestReceipt { request_id: string; settings_revision: number; replayed: boolean; admissions: OperationsAdmission[] }
export const OPERATIONS_LIFECYCLES = ["ACTIVE", "RECOVERED", "CLOSED_BY_CONFIGURATION"] as const;
export const OPERATIONS_OBSERVATIONS = ["FRESH", "NO_SAMPLES", "UNAVAILABLE", "BUILDING"] as const;
export const OPERATIONS_REASONS = ["INVESTIGATION", "PLANNED_MAINTENANCE", "RECEIVER_REPAIR"] as const;
export type OperationsReason = typeof OPERATIONS_REASONS[number];
export interface OperationsEvent {
  id: string; row_revision: number; version: number; rule: OperationsRuleKind; scope: OperationsScope;
  lifecycle: typeof OPERATIONS_LIFECYCLES[number]; observation: typeof OPERATIONS_OBSERVATIONS[number];
  occurred_at_ms: number; last_seen_ms: number; terminal_at_ms: number | null; occurrences: string;
  evidence: { affected_count: number; window_start_ms: number; window_end_ms: number; sample_requests: string[] };
  silence: { until_ms: number; reason: OperationsReason } | null; console_path: string;
}
export const OPERATIONS_DELIVERY_STATES = ["PENDING", "DISPATCHING", "RETRY_PENDING", "ACCEPTED", "FAILED", "EXPIRED", "SUPERSEDED", "CANCELLED"] as const;
export const OPERATIONS_DELIVERY_PHASES = ["FIRST", "REPEAT", "RECOVERY", "RESEND", "TEST"] as const;
export const OPERATIONS_DELIVERY_OUTCOMES = ["ACCEPTED", "RETRYABLE", "PERMANENT_FAILURE", "UNKNOWN"] as const;
export const OPERATIONS_DELIVERY_CODES = ["OUTCOME_ONLY", "LEASE_EXPIRED", "ACCEPTED", "HTTP_RETRYABLE", "HTTP_REJECTED", "INVALID_CLAIM", "SECRET_UNAVAILABLE", "INVALID_PAYLOAD", "PAYLOAD_TOO_LARGE", "DEADLINE", "CONNECTION_UNCERTAIN", "RESPONSE_TOO_LARGE", "RESPONSE_READ_FAILED", "UNSUPPORTED_ENCODING", "TRANSPORT_UNAVAILABLE", "SMTP_RETRYABLE", "SMTP_REJECTED", "TLS_REQUIRED", "TLS_FAILED", "AUTHENTICATION_UNAVAILABLE"] as const;
export interface OperationsDeliveryResult {
  outcome: typeof OPERATIONS_DELIVERY_OUTCOMES[number]; code: typeof OPERATIONS_DELIVERY_CODES[number];
  http_status: number | null; smtp_status: number | null; retry_after_ms: number | null;
}
export interface OperationsDelivery {
  id: string; event_id: string | null; phase: typeof OPERATIONS_DELIVERY_PHASES[number]; sequence: string;
  settings_revision: number; channel: "WEBHOOK" | "SMTP"; admission: OperationsAdmission; occurred_at_ms: number;
  state: typeof OPERATIONS_DELIVERY_STATES[number] | null; attempt_count: number; next_attempt_at_ms: number | null;
  expires_at_ms: number | null; terminal_at_ms: number | null; last_outcome: typeof OPERATIONS_DELIVERY_OUTCOMES[number] | null;
  attempts: Array<{ id: string; attempt_number: number; started_at_ms: number; finished_at_ms: number | null; result: OperationsDeliveryResult | null }>;
}
export interface OperationsPage<T> { items: T[]; next_cursor: string | null }
export interface OperationsEventFilters { rule?: OperationsRuleKind; lifecycle?: typeof OPERATIONS_LIFECYCLES[number] }
export interface OperationsEventQuery extends OperationsEventFilters { cursor?: string; limit?: number }
export interface OperationsDeliveryQuery { event_id: string; cursor?: string; limit?: number }
export interface OperationsEventCommand { expected_revision: number; reason?: OperationsReason; until_ms?: number }
export interface OperationsEventReceipt { event: OperationsEvent; sequence: string | null; admissions: OperationsAdmission[] }
