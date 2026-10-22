import type { UserOperation } from "../../router/management-permissions.ts";
import type { ChannelType, BillingScene } from "./index.ts";
export const OPERATION_KINDS = [
  "PROVIDER_CREATE",
  "PROVIDER_UPDATE",
  "PROVIDER_DELETE",
  "PROVIDER_BOOTSTRAP",
  "PROVIDER_CREDENTIAL_CREATE",
  "PROVIDER_CREDENTIAL_UPDATE",
  "PROVIDER_CREDENTIAL_DELETE",
  "PROVIDER_CREDENTIAL_REVEAL",
  "PROVIDER_CHECK",
  "MODEL_CREATE",
  "MODEL_UPDATE",
  "MODEL_DELETE",
  "MODEL_BILLING_UPDATE",
  "MODEL_IMPORT",
  "MODEL_IMPORT_COMMAND",
  "MODEL_BATCH_COMMAND",
  "MODEL_BATCH_UPDATE",
  "LOGICAL_MODEL_CREATE",
  "LOGICAL_MODEL_UPDATE",
  "LOGICAL_MODEL_DELETE",
  "REQUEST_PATCH_APPLY_COMMAND",
  "REQUEST_PATCH_CREATE",
  "REQUEST_PATCH_REPLACE",
  "REQUEST_PATCH_DELETE",
  "RATE_CARD_CREATE",
  "RATE_CARD_VERSION_CREATE",
  "RATE_CARD_VERSION_CANCEL",
  "PRICING_SCHEDULE_CREATE",
  "PRICING_SCHEDULE_UPDATE",
  "PRICING_SCHEDULE_VERSION_CREATE",
  "PRICING_SCHEDULE_VERSION_CANCEL",
  "PRICING_ADJUSTMENT_CREATE",
  "PRICING_ADJUSTMENT_STOP",
  "PRICING_ADJUSTMENT_DELETE",
  "FX_MANUAL_RECORD",
  "FX_SOURCE_CONFIGURE",
  "FX_REFRESH",
  "USER_CREATE",
  "USER_UPDATE",
  "USER_PASSWORD_RESET",
  "USER_ROLE_CHANGE",
  "USER_TOTP_CLEAR",
  "SELF_PASSWORD_CHANGE",
  "SELF_TOTP_SECRET_ISSUE",
  "SELF_TOTP_ENROLL",
  "SELF_TOTP_REPLACE",
  "SELF_TOTP_DISABLE",
  "SELF_TOTP_RECOVERY",
  "SELF_LOGOUT_ALL",
  "USER_GROUP_CREATE",
  "USER_GROUP_UPDATE",
  "USER_GROUP_DELETE",
  "USER_GROUP_MEMBERS_REPLACE",
  "DEFAULT_GROUP_SET",
  "USER_KEY_CREATE",
  "USER_KEY_UPDATE",
  "USER_KEY_ROTATE",
  "USER_KEY_SECRET_REPLACE",
  "USER_KEY_REVOKE",
  "USER_KEY_REVEAL",
  "KEY_POLICY_UPDATE",
  "USER_WALLET_ADJUST",
  "USER_PLAN_REPLACE",
  "USER_PLAN_DISABLE",
  "ARTIFACT_READ",
  "DIAGNOSTIC_EXECUTE",
  "DIAGNOSTIC_SETTINGS_UPDATE",
  "STATISTICS_RECONCILE",
  "STATISTICS_REPAIR",
  "COST_RECONCILE",
  "COST_USD_BACKFILL",
  "NOTIFICATION_SETTINGS_UPDATE",
  "NOTIFICATION_TEST",
  "OPERATIONS_EVENT_SILENCE",
  "OPERATIONS_EVENT_UNSILENCE",
  "OPERATIONS_EVENT_RESEND",
] as const;
export type OperationKind = (typeof OPERATION_KINDS)[number];

export const TARGET_KINDS = [
  "PROVIDER",
  "PROVIDER_CREDENTIAL",
  "PHYSICAL_MODEL",
  "LOGICAL_MODEL",
  "REQUEST_PATCH",
  "RATE_CARD",
  "PRICING_SCHEDULE",
  "PRICING_ADJUSTMENT",
  "FX",
  "USER",
  "USER_KEY",
  "USER_WALLET",
  "USER_PLAN",
  "USER_GROUP",
  "GROUP_POLICY",
  "KEY_POLICY",
  "DIAGNOSTIC_SETTINGS",
  "DIAGNOSTICS",
  "REQUEST_ARTIFACT",
  "STATISTICS",
  "MODEL_BATCH",
  "COST_ANALYSIS",
  "NOTIFICATION_SETTINGS",
  "OPERATIONS_EVENT",
] as const;
export type TargetKind = (typeof TARGET_KINDS)[number];

export const OPERATION_PHASES = [
  "STARTED",
  "COMMITTED",
  "RUNTIME_SYNCHRONIZED",
  "COMMITTED_SYNC_FAILED",
  "ACCESS_AUTHORIZED",
  "READ_STARTED",
  "READ_COMPLETED",
  "READ_INTERRUPTED",
  "SUCCEEDED",
  "FAILED",
  "DENIED",
  "UNKNOWN",
] as const;
export type OperationPhase = (typeof OPERATION_PHASES)[number];

export const OPERATION_RESULTS = [
  "ACCEPTED",
  "COMMITTED",
  "COMPLETED",
  "AUTHORIZED",
  "INTERRUPTED",
  "CONFLICT",
  "INVALID_INPUT",
  "NOT_FOUND",
  "FORBIDDEN",
  "STORAGE_UNAVAILABLE",
  "RUNTIME_SYNC_FAILED",
  "TRANSPORT_FAILED",
  "TIMED_OUT",
  "CANCELLED",
  "UNKNOWN",
] as const;
export type OperationResult = (typeof OPERATION_RESULTS)[number];

export type OperationTarget =
  | { kind: "UNRESOLVED"; target_kind: TargetKind; requested_id: number | null }
  | { kind: "PROVIDER" | "LOGICAL_MODEL" | "RATE_CARD" | "PRICING_SCHEDULE" | "USER" | "USER_GROUP" | "OPERATIONS_EVENT"; id: number }
  | { kind: "PROVIDER_CREDENTIAL" | "PHYSICAL_MODEL"; provider_id: number; id: number }
  | { kind: "REQUEST_PATCH"; provider_id: number; model_id: number | null; id: number }
  | { kind: "PRICING_ADJUSTMENT"; model_id: number; id: number }
  | { kind: "USER_KEY"; user_id: number; id: number }
  | { kind: "USER_WALLET" | "USER_PLAN"; user_id: number; id?: number }
  | { kind: "DIAGNOSTICS"; provider_id: number; model_id: number }
  | { kind: "REQUEST_ARTIFACT"; request_id: string; artifact_kind: "DOWNSTREAM_REQUEST" | "UPSTREAM_REQUEST" | "UPSTREAM_RESPONSE" | "DOWNSTREAM_RESPONSE" }
  | { kind: "FX" | "GROUP_POLICY" | "KEY_POLICY" | "DIAGNOSTIC_SETTINGS" | "STATISTICS" | "MODEL_BATCH" | "COST_ANALYSIS" | "NOTIFICATION_SETTINGS" };

export type OperationSummary =
  | { kind: "ATTEMPT" | "ACCESS" | "EXECUTION" }
  | { kind: "BATCH"; item_count: number }
  | { kind: "PROVIDER"; is_enabled: boolean | null; channel: ChannelType | null; credential_changed: boolean; balance_config_changed: boolean }
  | { kind: "MODEL"; is_enabled: boolean | null; billing_changed: boolean; public_names_changed: boolean; billing_scene: BillingScene | null; billing_profile_id: number | null }
  | { kind: "PATCH"; rule_count: number; public_name_count: number }
  | { kind: "PRICING"; version_id: number | null; factor_ppm: number | null; currency: string | null; effective_from: number | null }
  | { kind: "FX"; base_currency: string | null; quote_currency: string | null; rate_numerator: string | null; rate_denominator: string | null; automatic_enabled: boolean | null }
  | { kind: "USER"; is_enabled: boolean | null; role: "admin" | "manager" | "user" | null; limits_changed: boolean; credential_revision: number | null }
  | { kind: "SECURITY"; password_changed: boolean; totp_changed: boolean; sessions_invalidated: boolean; credential_revision: number | null }
  | { kind: "KEY"; is_enabled: boolean | null; credential_changed: boolean }
  | { kind: "WALLET"; operation_id: string; operation: "ADD" | "DEDUCT" | "SET_TO"; requested_amount_picos: string; amount_picos: string; currency: string }
  | { kind: "PLAN"; is_enabled: boolean }
  | { kind: "GROUP"; member_count: number; rule_count: number }
  | { kind: "GROUP_POLICY"; default_group_id: number | null }
  | { kind: "KEY_POLICY"; max_keys: number }
  | { kind: "DIAGNOSTIC_SETTINGS"; consumer_key_id: number | null }
  | { kind: "NOTIFICATION_SETTINGS"; webhook_enabled: boolean; email_enabled: boolean; secret_changed: boolean }
  | { kind: "EVENT"; silence_until: number | null };

export interface OperationStage {
  operation_id: number; sequence: number; phase: OperationPhase; result: OperationResult;
  occurred_at: number; request_id: string | null;
}
export interface OperationAuditItem {
  id: number;
  actor: { identity: { user_id: number; username: string }; role: "admin" | "manager" };
  kind: OperationKind; permission: UserOperation;
  boundary: "DATABASE_MUTATION" | "SENSITIVE_ACCESS" | "EXTERNAL_COMMAND";
  target: OperationTarget; summary: OperationSummary; occurred_at: number; revision: number | null;
  links: { parent_operation_id: number | null; request_id: string | null };
  schema_version: 1; denied: boolean; stages: OperationStage[];
}
export interface OperationAuditPage { items: OperationAuditItem[]; total: number; next_cursor: string | null }
export interface OperationAuditDetail { record: OperationAuditItem; children_count: number }
export interface OperationAuditOptions {
  actors: Array<{ user_id: number; username: string }>; actors_truncated: boolean;
  targets: Array<{ value: string; target: OperationTarget }>; targets_truncated: boolean;
  kinds: OperationKind[]; phases: OperationPhase[]; results: OperationResult[];
}
export interface OperationAuditFilters {
  from_ms?: number; to_ms?: number; actor_user_id?: number; kind?: OperationKind;
  target_kind?: TargetKind; target?: string; phase?: OperationPhase; result?: OperationResult;
  parent_operation_id?: number; request_id?: string;
}
export interface OperationAuditQuery extends OperationAuditFilters { limit?: number; cursor?: string }
