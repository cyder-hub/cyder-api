import type { ModelKind } from "./models";
import type { UpstreamProfileType } from "./providers";

export type DownstreamProtocol = "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
export type UpstreamProtocol = DownstreamProtocol;
export type RequestOperation =
  | "GENERATION"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS"
  | "MODELS_LIST";
export type RequestRecordStatus = "SUCCESS" | "ERROR" | "CANCELLED";
export type RequestStreamMode = "STREAMING" | "NON_STREAMING" | "UNKNOWN";
export type ExecutionStage =
  | "receive"
  | "authentication"
  | "parse"
  | "capability"
  | "patch"
  | "transform"
  | "materialize"
  | "governance"
  | "connect"
  | "upstream_response"
  | "downstream_send";
export type ResponseVisibility =
  | "not_visible"
  | "headers_committed"
  | "body_started"
  | "unknown";
export type TimeoutPhase =
  | "connect"
  | "request_send"
  | "first_byte"
  | "response_idle"
  | "total";
export interface ApiKeySnapshot {
  id: number;
  name: string;
  key_prefix: string;
  key_last4: string;
}

export interface ProviderSnapshot {
  id: number;
  provider_key: string;
  name: string;
}

export interface ModelSnapshot {
  id: number;
  name: string;
  real_model_name: string;
  model_kind: ModelKind;
}

export interface ProviderKeySnapshot {
  id: number;
  key_prefix: string;
  key_last4: string;
}

export interface UrlMetadata {
  value: string;
  truncated: boolean;
  original_bytes: number;
}

export interface SourceSnapshotSummary {
  id: number;
  profile_type: UpstreamProfileType;
  upstream_protocol: UpstreamProtocol;
  selection_reason: string;
  provider_key: ProviderKeySnapshot | null;
}

export interface SourceSnapshot extends SourceSnapshotSummary {
  base_url: UrlMetadata | null;
}

export interface TargetSnapshotSummary {
  provider: ProviderSnapshot;
  model: ModelSnapshot;
  source: SourceSnapshotSummary | null;
}

export interface TargetSnapshot {
  provider: ProviderSnapshot;
  model: ModelSnapshot;
  source: SourceSnapshot | null;
}

export interface RequestRecordListItem {
  identity: {
    request_id: string;
    client_request_id: string | null;
    api_key: ApiKeySnapshot;
  };
  request: {
    operation: RequestOperation;
    downstream_protocol: DownstreamProtocol;
    stream_mode: RequestStreamMode;
    requested_model_name: string | null;
    base_requested_model_name: string | null;
    resolved_patch_suffix: string | null;
  };
  target: TargetSnapshotSummary | null;
  outcome: {
    status: RequestRecordStatus;
    terminal_stage: ExecutionStage;
    visibility: ResponseVisibility;
    error_code: string | null;
    error_http_status: number | null;
    upstream_http_status: number | null;
  };
  timing: {
    received_at: number;
    completed_at: number;
    total_duration_ms: number;
  };
  usage_summary: { total_tokens: number } | null;
  cost_summary: {
    estimated_cost_nanos: number;
    estimated_cost_currency: string;
  } | null;
}

export interface RequestRecordListPage {
  items: RequestRecordListItem[];
  next_cursor: string | null;
}

export interface RequestRecordDetail {
  identity: RequestRecordListItem["identity"] & {
    client_ip: string | null;
  };
  request: RequestRecordListItem["request"] & {
    downstream_method: string;
    downstream_request_url: UrlMetadata | null;
  };
  target: TargetSnapshot | null;
  upstream: {
    upstream_method: string | null;
    upstream_request_url: UrlMetadata | null;
    upstream_http_status: number | null;
  } | null;
  outcome: {
    status: RequestRecordStatus;
    terminal_stage: ExecutionStage;
    visibility: ResponseVisibility;
    error_code: string | null;
    error_http_status: number | null;
    timeout_phase: TimeoutPhase | null;
    retry_after_seconds: number | null;
    error_summary: string | null;
    error_summary_truncated: boolean | null;
    error_summary_original_bytes: number | null;
  };
  timing: {
    received_at: number;
    completed_at: number;
    persisted_at: number;
    total_duration_ms: number;
    upstream_request_sent_after_ms: number | null;
    upstream_response_headers_after_ms: number | null;
    upstream_first_body_chunk_after_ms: number | null;
    first_response_body_after_ms: number | null;
    first_token_after_ms: number | null;
    max_upstream_response_idle_ms: number | null;
  };
  usage_summary: {
    total_input_tokens: number;
    total_output_tokens: number;
    input_text_tokens: number;
    output_text_tokens: number;
    input_image_tokens: number;
    output_image_tokens: number;
    cache_read_tokens: number;
    cache_write_tokens: number;
    reasoning_tokens: number;
    total_tokens: number;
  } | null;
  cost_summary: {
    estimated_cost_nanos: number;
    estimated_cost_currency: string;
    cost_catalog_id: number;
    cost_catalog_version_id: number;
    snapshot: unknown;
  } | null;
}

export type DiagnosticScope =
  | "SOURCE"
  | "API_KEY_ACL"
  | "API_KEY_GOVERNANCE"
  | "PROVIDER_KEY"
  | "REQUEST_PATCH"
  | "EVIDENCE";

export type DiagnosticEventKind =
  | "SOURCE_SELECTED"
  | "SOURCE_SELECTION_FAILED"
  | "ACL_ALLOWED"
  | "ACL_DENIED"
  | "GOVERNANCE_ADMITTED"
  | "GOVERNANCE_REJECTED"
  | "GOVERNANCE_FAILED"
  | "PROVIDER_KEY_SELECTED"
  | "PROVIDER_KEY_SELECTION_FAILED"
  | "PATCH_EVALUATED"
  | "PATCH_LAYER"
  | "PATCH_RULE_APPLIED"
  | "PATCH_RULE_OVERRIDDEN"
  | "PATCH_CONFLICT"
  | "COLLECTION_TRUNCATED";

export interface RequestDiagnosticEventCommon {
  sequence: number;
  scope: DiagnosticScope;
  stage: ExecutionStage;
  event_schema_version: 1;
  occurred_after_ms: number;
  summary: string;
  summary_truncated: boolean;
  summary_original_bytes: number;
}

export type RequestDiagnosticEventOf<
  Kind extends DiagnosticEventKind,
  Detail,
> = RequestDiagnosticEventCommon & {
  kind: Kind;
  detail: Detail;
};

export type SourceSelectionMode = "INHERIT_ALL" | "EXPLICIT";
export type SourceSelectionReason =
  | "PROTOCOL_MATCH"
  | "PROVIDER_DEFAULT_TRANSFORM"
  | "MODEL_DEFAULT_TRANSFORM";
export type SourceSelectionFailure =
  | "INVALID_MODE_BINDING_STATE"
  | "BINDING_PROVIDER_MISMATCH"
  | "BINDING_SOURCE_MISSING"
  | "DUPLICATE_SOURCE"
  | "DUPLICATE_DEFAULT"
  | "EXPLICIT_EMPTY"
  | "NO_ENABLED_SOURCE"
  | "NO_PROTOCOL_MATCH"
  | "PROVIDER_DEFAULT_MISSING"
  | "PROVIDER_DEFAULT_UNAVAILABLE"
  | "MODEL_DEFAULT_MISSING"
  | "MODEL_DEFAULT_UNAVAILABLE";

export interface SourceSelectedDiagnosticDetail {
  mode: SourceSelectionMode;
  downstream_protocol: DownstreamProtocol;
  reason: SourceSelectionReason;
  source_id: number;
  total_count: number;
  eligible_count: number;
  protocol_match_count: number;
}

export interface SourceSelectionFailedDiagnosticDetail {
  mode: SourceSelectionMode;
  downstream_protocol: DownstreamProtocol;
  failure: SourceSelectionFailure;
  total_count: number;
  eligible_count: number;
  protocol_match_count: number;
}

export interface AclDecisionDiagnosticDetail {
  origin: "RULE" | "DEFAULT";
  effect: "ALLOW" | "DENY";
  rule_id: number | null;
  rule_scope: "PROVIDER" | "MODEL" | null;
}

export type GovernanceDimension =
  | "RPM"
  | "CONCURRENCY"
  | "DAILY_REQUESTS"
  | "DAILY_TOKENS"
  | "MONTHLY_TOKENS"
  | "DAILY_BUDGET"
  | "MONTHLY_BUDGET";

export interface GovernanceRejectedDiagnosticDetail {
  dimension: GovernanceDimension;
  limit: number;
  observed: number;
  currency: string | null;
  retry_after_ms: number | null;
}

export interface GovernanceFailedDiagnosticDetail {
  failure: "RUNTIME_STATE_UNAVAILABLE";
}

export type ProviderKeySelectionStrategy = "QUEUE" | "RANDOM";

export interface ProviderKeySelectedDiagnosticDetail {
  strategy: ProviderKeySelectionStrategy;
  eligible_count: number;
  provider_key_id: number;
}

export interface ProviderKeySelectionFailedDiagnosticDetail {
  strategy: ProviderKeySelectionStrategy;
  eligible_count: number;
  failure: "NO_ENABLED_KEY" | "RUNTIME_STATE_UNAVAILABLE";
}

export type PatchVariantOrigin =
  | "SOURCE_BASE"
  | "MODEL_BASE"
  | "SOURCE_SUFFIX"
  | "MODEL_SUFFIX";
export type PatchLayerStatus =
  | "EFFECTIVE"
  | "OVERRIDDEN"
  | "CONFLICTED"
  | "MASKED"
  | "DORMANT";
export type PatchPlacement = "HEADER" | "QUERY" | "BODY";
export type PatchAction = "SET" | "REMOVE";

export interface PatchEvaluatedDiagnosticDetail {
  source_id: number;
  model_id: number | null;
  suffix: string | null;
  suffix_truncated: boolean | null;
  suffix_original_bytes: number | null;
  executable: boolean;
  relevant_layer_count: number;
  applied_count: number;
  overridden_count: number;
  conflict_count: number;
  failure: "CONFLICT" | "INVALID_CONFIGURATION" | null;
}

export interface PatchLayerDiagnosticDetail {
  variant_id: number;
  origin: PatchVariantOrigin;
  status: PatchLayerStatus;
  rule_count: number;
  enabled: boolean;
  tombstone: boolean;
}

export interface PatchRuleDiagnosticDetailCommon {
  variant_id: number;
  rule_id: number;
  origin: PatchVariantOrigin;
  placement: PatchPlacement;
  target: string;
  target_truncated: boolean;
  target_original_bytes: number;
  action: PatchAction;
}

export interface PatchRuleAppliedDiagnosticDetail
  extends PatchRuleDiagnosticDetailCommon {
  application_order: number;
}

export interface PatchRuleOverriddenDiagnosticDetail
  extends PatchRuleDiagnosticDetailCommon {
  effective_rule_id: number;
}

export interface PatchConflictDiagnosticDetail {
  lower_variant_id: number;
  lower_rule_id: number;
  lower_origin: PatchVariantOrigin;
  higher_variant_id: number;
  higher_rule_id: number;
  higher_origin: PatchVariantOrigin;
  placement: "BODY";
  lower_target: string;
  lower_target_truncated: boolean;
  lower_target_original_bytes: number;
  higher_target: string;
  higher_target_truncated: boolean;
  higher_target_original_bytes: number;
  target_relation:
    | "EQUAL"
    | "LOWER_ANCESTOR_OF_HIGHER"
    | "LOWER_DESCENDANT_OF_HIGHER";
}

export interface CollectionTruncatedDiagnosticDetail {
  limit: 256;
  observed: number;
  recorded: number;
  omitted: number;
  omitted_applied: number;
  omitted_overridden: number;
  omitted_conflict: number;
}

export type EmptyDiagnosticDetail = { readonly [Key in never]: never };

export type RequestDiagnosticEvent =
  | RequestDiagnosticEventOf<"SOURCE_SELECTED", SourceSelectedDiagnosticDetail>
  | RequestDiagnosticEventOf<
      "SOURCE_SELECTION_FAILED",
      SourceSelectionFailedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<"ACL_ALLOWED", AclDecisionDiagnosticDetail>
  | RequestDiagnosticEventOf<"ACL_DENIED", AclDecisionDiagnosticDetail>
  | RequestDiagnosticEventOf<"GOVERNANCE_ADMITTED", EmptyDiagnosticDetail>
  | RequestDiagnosticEventOf<
      "GOVERNANCE_REJECTED",
      GovernanceRejectedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "GOVERNANCE_FAILED",
      GovernanceFailedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "PROVIDER_KEY_SELECTED",
      ProviderKeySelectedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "PROVIDER_KEY_SELECTION_FAILED",
      ProviderKeySelectionFailedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<"PATCH_EVALUATED", PatchEvaluatedDiagnosticDetail>
  | RequestDiagnosticEventOf<"PATCH_LAYER", PatchLayerDiagnosticDetail>
  | RequestDiagnosticEventOf<
      "PATCH_RULE_APPLIED",
      PatchRuleAppliedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "PATCH_RULE_OVERRIDDEN",
      PatchRuleOverriddenDiagnosticDetail
    >
  | RequestDiagnosticEventOf<"PATCH_CONFLICT", PatchConflictDiagnosticDetail>
  | RequestDiagnosticEventOf<
      "COLLECTION_TRUNCATED",
      CollectionTruncatedDiagnosticDetail
    >;

export interface RequestDiagnosticTimeline {
  diagnostics_schema_version: 1;
  request_id: string;
  event_count: number;
  has_truncation: boolean;
  events: RequestDiagnosticEvent[];
}

export interface RequestRecordListParams {
  request_id?: string;
  client_request_id?: string;
  api_key_id?: number;
  provider_id?: number;
  model_id?: number;
  source_id?: number;
  provider_key_id?: number;
  operation?: RequestOperation;
  status?: RequestRecordStatus;
  stream_mode?: RequestStreamMode;
  downstream_protocol?: DownstreamProtocol;
  upstream_protocol?: UpstreamProtocol;
  terminal_stage?: ExecutionStage;
  visibility?: ResponseVisibility;
  error_code?: string;
  received_at_from?: number;
  received_at_to?: number;
  total_duration_ms_min?: number;
  total_duration_ms_max?: number;
  total_tokens_min?: number;
  total_tokens_max?: number;
  estimated_cost_nanos_min?: number;
  estimated_cost_nanos_max?: number;
  cursor?: string;
  limit?: number;
}

// Transitional aliases are intentionally absent: consumers must use the
// RequestRecord nested contract and canonical request ID.
