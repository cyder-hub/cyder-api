import type { BillingScene, ModelCapability } from "./index.ts";

export const OPERATION_KINDS = [
  "PROVIDER_CREATE",
  "PROVIDER_UPDATE",
  "PROVIDER_DELETE",
  "PROVIDER_BOOTSTRAP",
  "PROVIDER_CREDENTIAL_CREATE",
  "PROVIDER_CREDENTIAL_UPDATE",
  "PROVIDER_CREDENTIAL_DELETE",
  "PROVIDER_CREDENTIAL_REVEAL",
  "MODEL_CREATE",
  "MODEL_UPDATE",
  "MODEL_DELETE",
  "MODEL_BILLING_UPDATE",
  "MODEL_IMPORT",
  "MODEL_BATCH_UPDATE",
  "LOGICAL_MODEL_CREATE",
  "LOGICAL_MODEL_UPDATE",
  "LOGICAL_MODEL_DELETE",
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
  "USER_CREATE",
  "USER_UPDATE",
  "USER_PASSWORD_RESET",
  "USER_ROLE_CHANGE",
  "USER_TOTP_CLEAR",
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
  "USER_PLAN_ENABLE",
  "USER_PLAN_DISABLE",
  "DIAGNOSTIC_SETTINGS_UPDATE"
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
  "MODEL_BATCH"
] as const;
export type TargetKind = (typeof TARGET_KINDS)[number];

export type AuditEntityId = string;
export function isAuditEntityId(value: unknown): value is AuditEntityId {
  return typeof value === "string" && /^[1-9][0-9]{0,18}$/.test(value) && BigInt(value) <= 9223372036854775807n;
}
export const OPERATION_RESULTS = ["SUCCESS", "PARTIAL", "FAILED", "UNKNOWN"] as const;
export type OperationResult = (typeof OPERATION_RESULTS)[number];
export const ITEM_OUTCOMES = ["APPLIED", "NOOP", "FAILED", "UNKNOWN"] as const;
export const FAILURE_REASONS = ["CONFLICT", "NOT_FOUND", "BUSINESS_REJECTED", "DATABASE_FAILURE", "EXECUTION_FAILED", "CANCELLED_BEFORE_EXECUTION"] as const;
export type FailureReason = (typeof FAILURE_REASONS)[number];
export const UNKNOWN_REASONS = ["COMMIT_UNCONFIRMED", "COMPLETION_LOST", "RESULT_UNAVAILABLE"] as const;
export type UnknownReason = (typeof UNKNOWN_REASONS)[number];
export const POST_COMMIT_FAILURES = ["CACHE_SYNCHRONIZATION_FAILED", "RESULT_READ_FAILED"] as const;
export type PostCommitFailure = (typeof POST_COMMIT_FAILURES)[number];
export interface OperationTarget { kind: TargetKind; id: AuditEntityId | null }
export interface ValueChange<T> { before: T; after: T }
interface FieldValues {
  NAME: string | null; NICKNAME: string | null; PROVIDER_KEY: string | null; PUBLIC_NAME: string | null; PATCH_SUFFIX: string | null;
  ENABLED: boolean | null; ROLE: "admin" | "manager" | "user" | null;
  ADMISSION_RPM: number | null; ADMISSION_CONCURRENCY: number | null; KEY_EXPIRES_AT: number | null;
  DEFAULT_GROUP: AuditEntityId | null; MAX_KEYS: number | null; DIAGNOSTIC_CONSUMER_KEY: AuditEntityId | null;
  FX_AUTOMATIC_ENABLED: boolean | null; GROUP_DEFAULT_ACTION: "ALLOW" | "DENY" | null;
  ADJUSTMENT_FACTOR_PPM: number | null; STARTS_AT: number | null; ENDS_AT: number | null;
}
export type FieldChange = { [K in keyof FieldValues]: { field: K; change: ValueChange<FieldValues[K]> } }[keyof FieldValues] | { field: "DESCRIPTION_EDITED" };
export interface SetChange<T> { added: T[]; removed: T[] }
export interface GroupRule { effect: "ALLOW" | "DENY"; target: OperationTarget }
export type SetFieldChange =
  | { field: "MODEL_CAPABILITIES"; change: SetChange<ModelCapability> }
  | { field: "USER_GROUPS"; change: SetChange<AuditEntityId> }
  | { field: "GROUP_RULES"; change: SetChange<GroupRule> };
export type VersionKind =
  | { kind: "PROVIDER" | "PHYSICAL_MODEL" | "LOGICAL_MODEL" | "REQUEST_PATCH" | "RATE_CARD" | "PRICING_SCHEDULE" | "USER_PLAN" }
  | { kind: "MODEL_BILLING_PROFILE"; scene: BillingScene };
export type VersionReference =
  | { change: "ADVANCED"; version_kind: VersionKind; before: AuditEntityId | null; after: AuditEntityId }
  | { change: "RETAINED"; version_kind: VersionKind; id: AuditEntityId };
export type FinancialReference =
  | { kind: "WALLET_ADJUSTMENT"; adjustment_receipt_id: string; transaction_id: AuditEntityId | null }
  | { kind: "MANUAL_FX"; fact_id: AuditEntityId }
  | { kind: "PLAN_GRANT"; cycle_id: AuditEntityId; transaction_id: AuditEntityId | null };
export const LIFECYCLE_CHANGES = ["CREATED", "DELETED", "REVOKED", "ARCHIVED", "STOPPED", "VERSION_CANCELLED", "SESSIONS_INVALIDATED"] as const;
export const SECRET_FIELDS = ["PROVIDER_CREDENTIAL", "USER_PASSWORD", "USER_TOTP", "USER_KEY"] as const;
export const SECRET_ACTIONS = ["SET", "REPLACED", "CLEARED"] as const;
export interface Changes {
  owner?: { kind: "PROVIDER" | "PHYSICAL_MODEL" | "USER"; id: AuditEntityId };
  fields?: FieldChange[]; sets?: SetFieldChange[]; versions?: VersionReference[];
  lifecycle?: Array<(typeof LIFECYCLE_CHANGES)[number]>;
  secrets?: Array<{ field: (typeof SECRET_FIELDS)[number]; action: (typeof SECRET_ACTIONS)[number] }>;
  financial?: FinancialReference[];
}
export type BatchItemOutcome =
  | { outcome: "APPLIED"; changes: Changes; post_commit_failure?: PostCommitFailure }
  | { outcome: "NOOP" }
  | { outcome: "FAILED"; reason: FailureReason }
  | { outcome: "UNKNOWN"; reason: UnknownReason; known_changes?: Changes };
export interface BatchItem { target: OperationTarget; unresolved_public_name?: string; outcome: BatchItemOutcome }
export interface BatchCounts { modified: number; noop: number; failed: number; unknown: number }
export type RecordContent =
  | { kind: "APPLIED"; changes: Changes; post_commit_failure?: PostCommitFailure }
  | { kind: "FAILED"; reason: FailureReason }
  | { kind: "UNKNOWN"; reason: UnknownReason; known_changes?: Changes }
  | { kind: "SECRET_RELEASED" }
  | { kind: "BATCH"; items: BatchItem[] };
export type AssociationReference =
  | { kind: "ROOT" | "RELATED" }
  | { kind: "VERSION"; version_kind: VersionKind; id: AuditEntityId }
  | FinancialReference;
export interface OperationAssociation {
  target: OperationTarget; reference: AssociationReference; name: string | null; available: boolean; href: string | null;
}
export interface OperationAuditItem {
  id: AuditEntityId; occurred_at: number; actor_user_id: AuditEntityId; actor_username: string | null;
  operation_kind: OperationKind; result: OperationResult; target_kind: TargetKind; target_id: AuditEntityId | null;
  target: OperationAssociation; batch_counts: BatchCounts | null; post_commit_failure_count: number;
}
export interface OperationAuditPage { items: OperationAuditItem[]; total: number; next_cursor: string | null }
export interface OperationAuditDetail { record: OperationAuditItem & { detail_json: { schema_version: 1; content: RecordContent } }; associations: OperationAssociation[] }
export interface OperationAuditOptions {
  actors: Array<{ user_id: AuditEntityId; username: string | null }>; actors_truncated: boolean;
  targets: Array<{ value: string; target: OperationTarget; association: OperationAssociation }>; targets_truncated: boolean;
  kinds: OperationKind[]; results: OperationResult[];
}
export interface OperationAuditFilters {
  from_ms?: number; to_ms?: number; actor_user_id?: AuditEntityId; kind?: OperationKind;
  target_kind?: TargetKind; target?: string; result?: OperationResult;
}
export interface OperationAuditQuery extends OperationAuditFilters { limit?: number; cursor?: string }
