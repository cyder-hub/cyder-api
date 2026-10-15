import type { ChannelApiId, ChannelType, GenerationApiPolicy } from "./providers";
import type {
  ApiRequestContractId,
  RequestPatchApplicability,
} from "./requestPatch";

export type DownstreamProtocol = "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
export type UpstreamProtocol = DownstreamProtocol;
export type RequestOperation =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS";
export type RequestRecordStatus = "SUCCESS" | "ERROR" | "CANCELLED";
export type ActualResponseMode =
  | "NOT_FORMED"
  | "NON_STREAMING"
  | "STREAMING";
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
export interface ChannelApiIdentity {
  channel_type: ChannelType;
  api_id: ChannelApiId;
}

interface FrozenChannelApiIdentity {
  provider_id: number;
  provider_version_id: number;
  model_id: number;
  model_version_id: number;
  api: ChannelApiIdentity;
  request_contract: ApiRequestContractId;
  rules_version: number;
}

type ChannelApiSelectionReason =
  | "ONLY_LEGAL_API"
  | "LOWEST_LOSS"
  | "PROTOCOL_MATCH"
  | "CHANNEL_DEFAULT";
type CurrentGenerationSelectionReason =
  | "PROTOCOL_MATCH"
  | "INSTANCE_DEFAULT"
  | "REMAINING_LOWEST_LOSS"
  | "REMAINING_PRIORITY";
interface FrozenGenerationApiPolicy {
  schema_version: 1;
  provider_id: number;
  provider_version_id: number;
  channel_type: ChannelType;
  rules_version: 2;
  policy: GenerationApiPolicy;
}
interface GenerationCandidateEvidence {
  api_id: ChannelApiId;
  disposition:
    | { eligibility: "ELIGIBLE"; loss: "LOSSLESS" | "CONTROLLED_MINOR" }
    | { eligibility: "EXCLUDED"; reason: string };
}
interface FrozenGenerationPlanningFailure {
  policy: FrozenGenerationApiPolicy;
  model_id: number;
  model_version_id: number;
  downstream_protocol: DownstreamProtocol;
  candidates: GenerationCandidateEvidence[];
}
interface FrozenGenerationSelection extends FrozenGenerationPlanningFailure {
  selected_api: ChannelApiId;
  selection_reason: CurrentGenerationSelectionReason;
}

export interface RequestCostSummary {
  rating_status: string | null;
  component_count: number;
  unknown_component_count: number;
  single_source_currency: string | null;
  known_source_amount_picos: number | null;
  known_source_amount_picos_exact: string | null;
  usd_amount_picos: number | null;
  usd_amount_picos_exact: string | null;
}

export interface RequestDiagnosticOrigin {
  source: "ADMIN_DIAGNOSTIC";
  entry_kind: string;
  case_id: string;
  template_version: number;
  step_ordinal: number;
  channel_type: ChannelType;
  api_id: ChannelApiId;
}

export interface RequestRecordListItem {
  record_id: number;
  request_id: string;
  api_key_id: number;
  api_key_name: string;
  api_key_credential_id: number;
  api_key_mask: string;
  provider_name: string | null;
  provider_credential_id: number | null;
  provider_credential_mask: string | null;
  user_id: number;
  user_name: string;
  operation: RequestOperation;
  status: RequestRecordStatus;
  terminal_stage: string;
  visibility: ResponseVisibility;
  error_code: string | null;
  requested_model_name: string;
  /**
   * Historical public name of the Logical Model the caller addressed, when the
   * request was resolved through one.
   */
  logical_model_name: string | null;
  /** Public name of the physical model that actually served the request. */
  physical_model_name: string | null;
  /** Upstream model name sent to the Provider; null until execution. */
  upstream_model_name: string | null;
  received_at: number;
  total_duration_ms: number;
  first_response_body_after_ms: number | null;
  first_token_after_ms: number | null;
  request_count: number;
  usage_completeness: string | null;
  usage_finality: string | null;
  known_input_tokens: string | null;
  known_cache_read_input_tokens: string | null;
  known_output_tokens: string | null;
  known_input_images: string | null;
  known_output_images: string | null;
  known_token_lower_bound: number | null;
  unknown_usage_count: number;
  settlement_status: string | null;
  diagnostic: RequestDiagnosticOrigin | null;
  cost: RequestCostSummary;
}

export interface RequestRecordListPage {
  items: RequestRecordListItem[];
  next_cursor: string | null;
  page: number | null;
  page_size: number | null;
  total: number | null;
  snapshot_at: number | null;
}

export interface RequestRecordDetail extends RequestRecordListItem {
  sensitive_content: import("./sensitiveContentSummary").SensitiveContentSummaryV1 | null;
  usage_quantities: RequestUsageQuantity[];
  image_results: RequestImageResult[];
  cost_components: RequestCostComponent[];
  cost_lines: RequestCostLine[];
  credit_settlement: RequestCreditSettlement | null;
  wallet_debit: RequestWalletDebit | null;
  valuation_usd?: RequestUsdProjection | null;
  wallet_usd?: RequestUsdProjection | null;
  diagnostics: RequestDiagnostic[];
}

export interface RequestUsageQuantity {
  component_ordinal: number;
  quantity_ordinal: number;
  measure: string;
  direction: string;
  modality: string;
  cache_kind: string;
  purpose: string;
  observation_scope: string;
  accounting_role: string;
  availability: string;
  quantity: string | null;
  source: string | null;
  unknown_reason: string | null;
}

export interface RequestImageResult {
  component_ordinal: number;
  result_ordinal: number;
  result_id: string;
  result_class: string;
  source: string;
  projected: boolean;
  width: number | null;
  width_source: string | null;
  height: number | null;
  height_source: string | null;
  resolution_namespace: string | null;
  resolution_value: string | null;
  resolution_source: string | null;
  quality_namespace: string | null;
  quality_value: string | null;
  quality_source: string | null;
}

/**
 * One priced selector line of a rated component: the observed quantity, the
 * Rate Card unit price it was quoted against, and the resulting amount.
 */
export interface RequestCostLine {
  component_ordinal: number;
  line_ordinal: number;
  selector_kind: "REQUEST_COUNT" | "USAGE";
  measure: string | null;
  direction: string | null;
  modality: string | null;
  cache_kind: string | null;
  purpose: string | null;
  observation_scope: string | null;
  quantity: string;
  pricing_quantity: string;
  unit_amount_picos: number;
  unit_amount_picos_exact: string;
  amount_picos: number;
  amount_picos_exact: string;
  unit_price_source: string;
  image_result_id: string | null;
}

export interface RequestCostComponent {
  component_ordinal: number;
  component_role: string;
  provider_id: number;
  model_id: number;
  rating_status: string;
  source_currency_code: string | null;
  source_amount_picos: number | null;
  valuation_amount_picos: string | null;
  valuation_applicable?: boolean;
  usd_amount_picos: number | null;
  wallet_debit_enabled: boolean;
  cost_attribution: "INCLUDED" | "EXCLUDED" | "UNCLASSIFIED";
  rate_card_id: number | null;
  rate_card_version_id: number | null;
  rate_card_schema_version: number | null;
  rate_card_effective_from: number | null;
  price_profile: string | null;
  schedule: { schedule_id: number; version_id: number; digest: string; matched: boolean } | null;
}

export interface RequestWalletDebit {
  account_currency_code: string;
  amount_picos: string;
  components: { component_ordinal: number; amount_picos: string }[];
  breakdown_complete: boolean;
}

export interface RequestUsdProjection {
  amount_kind: "VALUATION" | "WALLET_DEBIT";
  schema_version: number;
  source_coverage: "COMPLETE" | "PARTIAL" | "UNAVAILABLE";
  usd_amount_picos: string | null;
  components: {
    component_ordinal: number;
    source_currency_code: string | null;
    source_amount_picos: string | null;
    usd_amount_picos: string | null;
    missing_reason: string | null;
  }[];
}

export interface RequestCreditSettlementComponent {
  component_ordinal: number;
  source_currency_code: string | null;
  source_amount_picos: number | null;
  account_currency_code: string | null;
  converted_amount_picos: number | null;
  issue_code: string | null;
}

export interface RequestCreditSettlement {
  status: string;
  credit_account_id: number | null;
  account_currency_code: string | null;
  converted_amount_picos: number | null;
  unknown_exposure_added: boolean;
  failure_reason: string | null;
  components: RequestCreditSettlementComponent[];
}

export interface RequestDiagnostic {
  ordinal: number;
  code: string;
  component_ordinal: number | null;
  detail: string | null;
}

export type RequestEvidenceLifecycle = "OPEN" | "DRAINING" | "CLOSED" | "FAILED";

export interface EvidenceGapReasonCounts {
  freeze_invalid: number;
  canonical_encoding_failed: number;
  envelope_exceeds_buffer_budget: number;
  buffer_budget_exhausted: number;
  admission_waiters_full: number;
  admission_timeout: number;
  writer_not_accepting: number;
  retry_exhausted: number;
  permanent_persistence_error: number;
  conflicting_terminal: number;
  record_without_detail: number;
  worker_panicked: number;
  admission_task_unavailable: number;
}

export interface RequestEvidenceRuntime {
  evidence_schema_version: 21;
  lifecycle: RequestEvidenceLifecycle;
  accepting: boolean;
  degraded: boolean;
  queue_capacity: number;
  queue_depth: number;
  queue_high_water: number;
  max_buffered_bytes: number;
  buffered_bytes: number;
  buffered_bytes_high_water: number;
  admission_waiters: number;
  admission_waiters_high_water: number;
  in_flight: number;
  in_flight_high_water: number;
  enqueued: number;
  inserted: number;
  already_persisted: number;
  conflicts: number;
  retry_attempts: number;
  retry_exhausted: number;
  permanent_failures: number;
  gap_total: number;
  gaps_by_reason: EvidenceGapReasonCounts;
  notification_pending: number;
  notification_completed: number;
  notification_deferred: number;
  notification_failed: number;
  finalizations_active: number;
  finalizations_high_water: number;
  worker_panics: number;
  last_success_at: number | null;
  last_error_at: number | null;
  last_recovery_at: number | null;
}

export type RequestArtifactKind =
  | "DOWNSTREAM_REQUEST"
  | "UPSTREAM_REQUEST"
  | "UPSTREAM_RESPONSE"
  | "DOWNSTREAM_RESPONSE";
export type RequestArtifactPathKind =
  | "downstream-request"
  | "upstream-request"
  | "upstream-response"
  | "downstream-response";
export type RequestArtifactCaptureOutcome = "COMPLETE" | "PARTIAL" | "FAILED";
export type RequestArtifactPartialReason =
  | "EXECUTION_INTERRUPTED"
  | "CLIENT_CANCELLED"
  | "TIMEOUT"
  | "BODY_LIMIT_EXCEEDED"
  | "CAPTURE_CAPACITY_EXHAUSTED"
  | "CAPTURE_STORAGE_INTERRUPTED"
  | "SHUTDOWN_INTERRUPTED";
export type RequestArtifactFailureCode =
  | "BODY_READ_FAILED"
  | "BODY_DECODE_FAILED"
  | "BODY_LIMIT_EXCEEDED"
  | "BODY_BUILD_FAILED"
  | "ITEM_CAPACITY_EXHAUSTED"
  | "BYTE_CAPACITY_EXHAUSTED"
  | "DISK_RESERVE_EXHAUSTED"
  | "WRITER_UNAVAILABLE"
  | "COMPRESSION_FAILED"
  | "OBJECT_WRITE_FAILED"
  | "OBJECT_FINALIZE_FAILED"
  | "OBJECT_CONFLICT"
  | "COMPLETION_TIMEOUT"
  | "SHUTDOWN_INTERRUPTED";
export type RequestArtifactContentType =
  | "JSON"
  | "TEXT"
  | "BINARY"
  | "UNKNOWN";
export type RequestArtifactContentEncoding = "IDENTITY" | "GZIP" | "OTHER";
export type RequestArtifactObjectState =
  | "PRESENT"
  | "NOT_CREATED"
  | "MISSING"
  | "CORRUPT";

export interface RequestArtifactMetadata {
  artifact_kind: RequestArtifactKind;
  capture_outcome: RequestArtifactCaptureOutcome;
  partial_reason: RequestArtifactPartialReason | null;
  failure_code: RequestArtifactFailureCode | null;
  body_representation: "EXACT_APPLICATION_BODY_V1";
  storage_format: "GZIP_V1" | null;
  content_type: RequestArtifactContentType;
  content_encoding: RequestArtifactContentEncoding;
  original_size_bytes: number | null;
  stored_size_bytes: number | null;
  content_sha256: string | null;
  object_sha256: string | null;
  storage_backend: "LOCAL" | "S3" | null;
  object_state: RequestArtifactObjectState;
  captured_at: number;
  object_state_updated_at: number;
  last_verified_at: number | null;
}

export interface RequestArtifactList {
  artifact_schema_version: 4;
  request_id: string;
  actual_response_mode: ActualResponseMode;
  downstream_http_status: number | null;
  artifacts: RequestArtifactMetadata[];
}

export interface RequestArtifactContentHeaders {
  content_type: string;
  content_encoding: string | null;
  content_length: number | null;
  content_disposition: string;
}

export interface RequestArtifactContentResponse {
  body: ArrayBuffer;
  status: number;
  headers: RequestArtifactContentHeaders;
}

export type DiagnosticScope =
  | "CHANNEL_API"
  | "API_KEY_ACL"
  | "API_KEY_GOVERNANCE"
  | "PROVIDER_KEY"
  | "REQUEST_PATCH"
  | "TRANSFORM"
  | "EVIDENCE"
  | "USAGE"
  | "BILLING";

export type DiagnosticEventKind =
  | "CHANNEL_API_SELECTED"
  | "CHANNEL_API_PLANNING_FAILED"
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
  | "TRANSFORM_SEGMENT_SUMMARIZED"
  | "TRANSFORM_ISSUE_GROUPED"
  | "USAGE_OBSERVATION_DEGRADED"
  | "BILLING_DECISION"
  | "COLLECTION_TRUNCATED";

export interface RequestDiagnosticEventCommon {
  sequence: number;
  scope: DiagnosticScope;
  stage: ExecutionStage;
  event_schema_version: 4 | 5;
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

export type ChannelApiPlanningFailure =
  | "INSTANCE_UNAVAILABLE"
  | "UNSUPPORTED_OPERATION"
  | "NO_LEGAL_API"
  | "AMBIGUOUS_API"
  | "UNSUPPORTED_REQUEST_CONTRACT"
  | "INVALID_PATCH"
  | "UNSUPPORTED_CONTROL_FIELD"
  | "CRITICAL_SEMANTIC_MISMATCH";

export interface ChannelApiSelectedDiagnosticDetail {
  generation_selection?: FrozenGenerationSelection | null;
  identity: FrozenChannelApiIdentity;
  downstream_protocol: DownstreamProtocol;
  reason: ChannelApiSelectionReason | CurrentGenerationSelectionReason;
  total_count: number;
  eligible_count: number;
  protocol_match_count: number;
}

export interface ChannelApiPlanningFailedDiagnosticDetail {
  generation_planning_failure?: FrozenGenerationPlanningFailure | null;
  provider_id: number;
  channel_type: ChannelType;
  operation: RequestOperation;
  downstream_protocol: DownstreamProtocol;
  failure: ChannelApiPlanningFailure;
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
  | "MONTHLY_TOKENS";

export interface GovernanceRejectedDiagnosticDetail {
  dimension: GovernanceDimension;
  limit: number;
  observed: number;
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
  | "PROVIDER_BASE"
  | "MODEL_BASE"
  | "PROVIDER_SUFFIX"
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
  provider_id: number;
  request_contract: ApiRequestContractId;
  applicability: RequestPatchApplicability;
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
  applicability: RequestPatchApplicability;
  variant_id: number;
  version_id: number;
  origin: PatchVariantOrigin;
  status: PatchLayerStatus;
  rule_count: number;
  enabled: boolean;
  tombstone: boolean;
}

export interface PatchRuleDiagnosticDetailCommon {
  variant_id: number;
  version_id: number;
  rule_ordinal: number;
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
  effective_variant_id: number;
  effective_version_id: number;
  effective_rule_ordinal: number;
}

export interface PatchConflictDiagnosticDetail {
  lower_variant_id: number;
  lower_version_id: number;
  lower_rule_ordinal: number;
  lower_origin: PatchVariantOrigin;
  higher_variant_id: number;
  higher_version_id: number;
  higher_rule_ordinal: number;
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

export const TRANSFORM_SEGMENTS = [
  "REQUEST",
  "NON_STREAM_RESPONSE",
  "STREAM_RESPONSE",
] as const;
export type TransformSegment = (typeof TRANSFORM_SEGMENTS)[number];
export type TransformSegmentStatus =
  | "NOT_REACHED"
  | "NOT_REQUIRED"
  | "OBSERVED"
  | "EVIDENCE_INCOMPLETE";
export type TransformPhase =
  | "REQUEST_DECODE"
  | "REQUEST_ENCODE"
  | "RESPONSE_OBSERVE"
  | "RESPONSE_DECODE"
  | "RESPONSE_ENCODE"
  | "STREAM_DECODE"
  | "STREAM_ENCODE";
export type TransformOutcome =
  | "PASSTHROUGH"
  | "LOSSLESS"
  | "CONTROLLED_LOSS_MINOR"
  | "CONTROLLED_LOSS_MAJOR"
  | "EXPLICIT_REJECT"
  | "FATAL_ERROR"
  | "OBSERVATION_DEGRADED";
export const TRANSFORM_DIAGNOSTIC_OUTCOMES = [
  "FAILED",
  "LOSSY",
  "EXACT",
] as const;
export type TransformDiagnosticOutcome =
  (typeof TRANSFORM_DIAGNOSTIC_OUTCOMES)[number];
export type TransformIssueOutcome = Exclude<TransformDiagnosticOutcome, "EXACT">;
export const TRANSFORM_ISSUE_OUTCOMES = [
  "FAILED",
  "LOSSY",
] as const satisfies readonly TransformIssueOutcome[];
export const TRANSFORM_ACTIONS = [
  "PASS_THROUGH",
  "SEND",
  "DROP",
  "SYNTHESIZE",
  "REJECT",
  "TERMINATE",
] as const;
export type TransformAction = (typeof TRANSFORM_ACTIONS)[number];
export const TRANSFORM_FAILURE_ORIGINS = [
  "DOWNSTREAM_INPUT",
  "TARGET_CAPABILITY",
  "UPSTREAM_PAYLOAD",
  "TARGET_ENCODING",
  "INTERNAL_INVARIANT",
] as const;
export type TransformFailureOrigin =
  (typeof TRANSFORM_FAILURE_ORIGINS)[number];
export type TransformSemanticUnit =
  | "REQUEST_ENVELOPE"
  | "RESPONSE_ENVELOPE"
  | "STREAM_FRAME"
  | "TOP_K_PARAMETER"
  | "TOOL_DEFINITIONS"
  | "TOOL_ROLE_MESSAGE"
  | "RESPONSES_UNKNOWN_ITEM"
  | "TEXT"
  | "REFUSAL"
  | "IMAGE_URL"
  | "IMAGE_DATA"
  | "AUDIO_DATA"
  | "FILE_URL"
  | "FILE_DATA"
  | "FILE_ID"
  | "EXECUTABLE_CODE"
  | "TOOL_CALL"
  | "TOOL_RESULT"
  | "REASONING_CONTENT"
  | "IMAGE_DELTA"
  | "TOOL_CALL_DELTA"
  | "REASONING_DELTA"
  | "BLOB_DELTA"
  | "STREAM_ERROR"
  | "USAGE"
  | "MODEL"
  | "ROLE"
  | "STRUCTURED_OUTPUT"
  | "METADATA"
  | "LIFECYCLE";
export const TRANSFORM_REASON_CODES = [
  "SAME_WIRE_PASSTHROUGH",
  "POLICY_OVERRIDE",
  "LOSSLESS_CONVERSION",
  "UNSUPPORTED_TOP_K",
  "UNSUPPORTED_TOOL_DEFINITIONS",
  "UNSUPPORTED_TOOL_ROLE_MESSAGE",
  "UNSUPPORTED_TOOL_CALL_DELTA",
  "UNSUPPORTED_REASONING",
  "UNSUPPORTED_BLOB_DELTA",
  "UNSUPPORTED_STRUCTURED_ERROR",
  "UNSUPPORTED_REFUSAL",
  "UNSUPPORTED_CONTENT",
  "UNSUPPORTED_IMAGE_DETAIL",
  "MEDIA_DETAIL_NOT_PORTABLE",
  "MEDIA_FILENAME_NOT_PORTABLE",
  "MEDIA_DATA_URL_PARAMETERS_NOT_PORTABLE",
  "TEXT_DOCUMENT_MIME_NORMALIZED",
  "STRUCTURED_OUTPUT_METADATA_DROPPED",
  "STRUCTURED_OUTPUT_OUTER_METADATA_NOT_PORTABLE",
  "STRUCTURED_OUTPUT_ENVELOPE_NOT_PORTABLE",
  "GEMINI_PROPERTY_ORDERING_DROPPED",
  "UNSUPPORTED_IMAGE_DELTA",
  "UNKNOWN_SEMANTIC_UNIT",
  "DETERMINISTIC_TEXT_DOWNGRADE",
  "OBSERVATION_PARSE_FAILED",
  "SOURCE_DECODE_FAILED",
  "TARGET_ENCODE_FAILED",
  "TARGET_SERIALIZE_FAILED",
  "INVALID_PROTOCOL_SHAPE",
  "DIAGNOSTIC_OVERFLOW",
  "SYNTHETIC_ENVELOPE",
  "SYNTHETIC_ANTHROPIC_MAX_TOKENS",
  "SYNTHETIC_CORRELATION_ID",
  "SYNTHETIC_INDEX",
  "SYSTEM_INSTRUCTION_MERGED",
  "CONSECUTIVE_ROLE_MERGED",
  "TOOL_STRICTNESS_NOT_PORTABLE",
  "PARALLEL_TOOL_POLICY_NOT_PORTABLE",
  "THOUGHT_SIGNATURE_NOT_PORTABLE",
  "THOUGHT_SIGNATURE_REQUIRED",
  "TOOL_CORRELATION_SEED_REQUIRED",
  "REASONING_EFFORT_CLAMPED_TO_HIGH",
  "NO_SEMANTIC_OUTPUT",
  "UPSTREAM_USAGE_MISSING",
  "UPSTREAM_APPLICATION_FAILED",
  "ILLEGAL_UPSTREAM_TERMINAL",
  "UNKNOWN_INCOMPLETE_REASON",
  "UNKNOWN_STOP_REASON",
  "USAGE_COMPONENT_CONFLICT",
  "USAGE_SNAPSHOT_REGRESSED",
  "USAGE_OVERFLOW",
  "STREAM_EVENT_TYPE_MISMATCH",
  "STRICT_SCHEMA_CONSTRAINT_NOT_PORTABLE",
] as const;
export type TransformReasonCode = (typeof TRANSFORM_REASON_CODES)[number];

export type TransformDiagnosticsWindow = "15m" | "1h" | "6h" | "24h";

export interface TransformDiagnosticsEvaluatedWindow {
  window: TransformDiagnosticsWindow;
  window_start: number;
  window_end: number;
}

export interface TransformDiagnosticOutcomeBucket {
  outcome: TransformDiagnosticOutcome;
  request_count: number;
}

export interface TransformDiagnosticIssueAggregate {
  downstream_protocol: DownstreamProtocol;
  upstream_protocol: UpstreamProtocol | null;
  outcome: TransformIssueOutcome;
  action: TransformAction;
  reason_code: TransformReasonCode;
  failure_origin: TransformFailureOrigin | null;
  affected_request_count: number;
  occurrence_count: number;
}

export interface TransformDiagnosticsSummary
  extends TransformDiagnosticsEvaluatedWindow {
  scope_request_count: number;
  classified_request_count: number;
  not_reached_request_count: number;
  attention_request_count: number;
  outcomes: TransformDiagnosticOutcomeBucket[];
  top_issues: TransformDiagnosticIssueAggregate[];
}

export interface TransformProviderApiDiagnosticsSignal {
  provider_id: number;
  channel_api: ChannelApiIdentity;
  scope_request_count: number;
  classified_request_count: number;
  not_reached_request_count: number;
  attention_request_count: number;
  highest_attention_outcome: TransformDiagnosticOutcome | null;
  highest_attention_request_count: number;
}

export interface TransformSegmentSummaryDiagnosticDetail {
  segment: TransformSegment;
  total_fact_count: number;
  internal_retained_count: number;
  internal_dropped_count: number;
  issue_group_retained_count: number;
  omitted_fatal_issue_fact_count: number;
  omitted_reject_issue_fact_count: number;
  omitted_major_loss_issue_fact_count: number;
  omitted_observation_degraded_issue_fact_count: number;
  omitted_minor_loss_issue_fact_count: number;
  passthrough_count: number;
  lossless_count: number;
  controlled_loss_minor_count: number;
  controlled_loss_major_count: number;
  explicit_reject_count: number;
  fatal_error_count: number;
  observation_degraded_count: number;
  highest_outcome: TransformOutcome;
}

export interface TransformIssueDiagnosticDetail {
  segment: TransformSegment;
  phase: TransformPhase;
  semantic_unit: TransformSemanticUnit;
  outcome: TransformIssueOutcome;
  action: TransformAction;
  reason_code: TransformReasonCode;
  occurrence_count: number;
  first_internal_sequence: number;
  failure_origin: TransformFailureOrigin | null;
}

export interface CollectionTruncatedDiagnosticDetail {
  limit: 128;
  observed: number;
  recorded: number;
  omitted: number;
  omitted_applied: number;
  omitted_overridden: number;
  omitted_conflict: number;
}

export type UsageIssueReason =
  | "EXPECTED_FIELD_MISSING"
  | "MALFORMED_VALUE"
  | "ARITHMETIC_OVERFLOW"
  | "COMPONENT_CONFLICT"
  | "SNAPSHOT_REGRESSION"
  | "TERMINAL_USAGE_NOT_OBSERVED";

export type UsageField =
  | "token.uncached_input"
  | "token.cache_write"
  | "token.cache_read"
  | "token.output"
  | "request.count"
  | "image.input_count"
  | "image.output_count"
  | "reasoning_output_tokens"
  | "image_input_tokens"
  | "image_output_tokens";

export interface UsageObservationDegradedDiagnosticDetail {
  reason: UsageIssueReason;
  affected_fields: UsageField[];
}

export type BillingDiagnosticReason =
  | "MODEL_FREE"
  | "RATE_CARD_NOT_READY"
  | "FX_RATE_MISSING"
  | "FX_PAIR_MISSING"
  | "CREDIT_BALANCE_EXHAUSTED"
  | "CREDIT_STATE_UNAVAILABLE"
  | "SETTLEMENT_UNKNOWN";

export interface BillingDecisionDiagnosticDetail {
  reason: BillingDiagnosticReason;
}

export type EmptyDiagnosticDetail = { readonly [Key in never]: never };

export type RequestDiagnosticEvent =
  | RequestDiagnosticEventOf<"CHANNEL_API_SELECTED", ChannelApiSelectedDiagnosticDetail>
  | RequestDiagnosticEventOf<
      "CHANNEL_API_PLANNING_FAILED",
      ChannelApiPlanningFailedDiagnosticDetail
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
      "TRANSFORM_SEGMENT_SUMMARIZED",
      TransformSegmentSummaryDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "TRANSFORM_ISSUE_GROUPED",
      TransformIssueDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "USAGE_OBSERVATION_DEGRADED",
      UsageObservationDegradedDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "BILLING_DECISION",
      BillingDecisionDiagnosticDetail
    >
  | RequestDiagnosticEventOf<
      "COLLECTION_TRUNCATED",
      CollectionTruncatedDiagnosticDetail
    >;

export interface TransformSegmentContext {
  segment: "REQUEST";
  status: TransformSegmentStatus;
}

export type TransformResponseSegmentContext =
  | {
      segment: null;
      status: "NOT_REACHED";
    }
  | {
      segment: "NON_STREAM_RESPONSE" | "STREAM_RESPONSE";
      status: TransformSegmentStatus;
    };

export interface TransformContext {
  downstream_protocol: DownstreamProtocol;
  upstream_protocol: UpstreamProtocol | null;
  request_segment: TransformSegmentContext;
  response_segment: TransformResponseSegmentContext;
}

export interface RequestDiagnosticTimeline {
  diagnostics_schema_version: 17;
  request_id: string;
  events: RequestDiagnostic[];
}

export interface RequestRecordListParams {
  view?: import("./operationsStatistics").OperationsView;
  grouping?: import("./operationsStatistics").OperationsGrouping;
  group_kind?: import("./operationsStatistics").OperationsGroupKind;
  group_id?: string;
  primary_model_id?: string;
  response_mode?: import("./operationsStatistics").OperationsResponseMode;
  source?: import("./operationsStatistics").OperationsTrafficSource;
  failure_category?: import("./operationsStatistics").OperationsFailureCategory;
  request_source?: "STANDARD" | "ADMIN_DIAGNOSTIC";
  request_id?: string;
  client_request_id?: string;
  user_id?: number | string;
  api_key_id?: string;
  provider_id?: number | string;
  model_id?: number | string;
  channel_type?: ChannelType;
  api_id?: ChannelApiId;
  provider_credential_id?: number | string;
  logical_model_id?: number | string;
  requested_model_namespace?: "DIRECT" | "LOGICAL" | "UNKNOWN";
  requested_model_variant?: "BASE" | "SUFFIX" | "UNKNOWN";
  operation?: RequestOperation;
  status?: RequestRecordStatus;
  downstream_protocol?: DownstreamProtocol;
  visibility?: ResponseVisibility;
  error_code?: string;
  received_at_from?: number;
  received_at_to?: number;
  total_duration_ms_min?: number;
  total_duration_ms_max?: number;
  known_token_lower_bound_min?: string;
  known_token_lower_bound_max?: string;
  transform_outcome?: TransformDiagnosticOutcome;
  transform_segment?: TransformSegment;
  transform_issue_outcome?: TransformIssueOutcome;
  transform_action?: TransformAction;
  transform_reason_code?: TransformReasonCode;
  transform_failure_origin?: TransformFailureOrigin;
  transform_failure_origin_is_null?: boolean;
  cursor?: string;
  limit?: number;
  page?: number;
  page_size?: number;
  snapshot_at?: number;
}

// Transitional aliases are intentionally absent: consumers must use the
// RequestRecord nested contract and canonical request ID.
