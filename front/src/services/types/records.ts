import type { ChannelApiId, ChannelType } from "./providers";
import type { FxRateFact } from "./fxRates";

export type DownstreamProtocol = "OPENAI" | "RESPONSES" | "ANTHROPIC" | "GEMINI";
export type UpstreamProtocol = DownstreamProtocol;
export type RequestOperation =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS";
export const REQUEST_ERROR_CODES = ["authentication_error", "api_key_disabled_error", "api_key_expired_error", "invalid_request_error", "permission_error", "request_body_too_large_error", "unsupported_capability_error", "request_patch_conflict_error", "rate_limit_error", "concurrency_limit_error", "quota_exhausted_error", "credit_balance_exhausted", "service_unavailable", "configuration_restart_required", "client_cancelled_error", "gateway_shutdown_error", "server_error", "protocol_transform_error", "provider_configuration_error", "downstream_send_error", "upstream_invalid_request_error", "upstream_authentication_error", "upstream_rate_limit_error", "upstream_payload_too_large_error", "upstream_timeout_error", "upstream_service_error", "upstream_unexpected_status_error", "upstream_connect_error", "upstream_request_error", "upstream_response_error", "image_capacity_unavailable", "SENSITIVE_CONTENT_BLOCKED", "SENSITIVE_CONTENT_RULE_CONFLICT", "SENSITIVE_CONTENT_REPLACEMENT_COLLISION", "SENSITIVE_CONTENT_LIMIT_EXCEEDED", "SENSITIVE_CONTENT_POLICY_UNAVAILABLE", "SENSITIVE_CONTENT_BUSY", "SENSITIVE_CONTENT_PROCESSING_FAILED"] as const;
export type RequestErrorCode = typeof REQUEST_ERROR_CODES[number];
export type RequestRecordStatus = "SUCCESS" | "ERROR" | "CANCELLED";
export const REQUEST_TRANSFORM_STATUSES = ["NOT_EXECUTED", "PASSTHROUGH", "CONVERTED", "LOSSY", "REJECTED", "ERROR", "UNKNOWN"] as const;
export type RequestTransformStatus = (typeof REQUEST_TRANSFORM_STATUSES)[number];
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

export type { RequestBilling, RequestTerminalDetail, SavedUsage, SavedImage, SavedImageSpec, SavedPrice, SavedOwnerBilling, SavedToolBilling, SavedPricingIssue, PricingStatus, WalletSettlementStatus } from "./recordBilling";
import type { RequestBilling, RequestTerminalDetail, PricingStatus, WalletSettlementStatus } from "./recordBilling";
export type RequestMoneyMetric = "VALUATION" | "COST" | "WALLET_DEBIT";

export interface RequestMoneyAmount { currency: "USD" | "CNY"; amount_picos: string; usd_amount_picos: string }
export interface RequestUsageSummary {
  status: "FINAL_COMPLETE" | "FINAL_PARTIAL" | "NON_FINAL" | null;
  known_token_lower_bound: string | null;
  known_input_tokens: string | null;
  known_output_tokens: string | null;
  known_uncached_input_tokens: string | null;
  known_cache_read_input_tokens: string | null;
  known_cache_write_input_tokens: string | null;
  known_input_images: string | null;
  known_output_images: string | null;
  primary_output_tokens: string | null;
}
export interface RequestToolDetail {
  request_record_id: string; tool_ordinal: number; tool_kind: "IMAGE_MODEL" | "ADVISOR_MODEL" | "SEARCH";
  model_version_id: string | null; model_id: string | null; provider_id: string | null;
  model_name: string | null; provider_name: string | null; upstream_model_name: string | null;
  upstream_reported_model: string | null; call_count: string; usage_flags: number;
  token_lower_bound: string; input_tokens: string; output_tokens: string; uncached_input_tokens: string;
  cache_read_input_tokens: string; cache_write_input_tokens: string; input_images: string; output_images: string;
  pricing_currency_code: "USD" | "CNY" | null; amount_picos: string; wallet_amount_picos: string; usd_amount_picos: string;
  pricing_status: PricingStatus; cost_status: PricingStatus; wallet_settlement_status: WalletSettlementStatus;
  accounting_flags: number; pricing_flags: number;
  detail: { producer_profile?: import("./recordBilling").SavedProducerProfile };
  billing: import("./recordBilling").SavedToolBilling;
}
export interface RequestRecordListItem {
  record_id: string;
  request_id: string;
  client_request_id: string | null;
  user_id: string;
  api_key_id: string | null;
  api_key_credential_id: string | null;
  logical_model_id: string | null;
  logical_model_version_id: string | null;
  model_id: string | null;
  model_version_id: string | null;
  provider_id: string | null;
  provider_version_id: string | null;
  provider_credential_id: string | null;
  api_id: ChannelApiId | null;
  requested_model_name: string | null;
  resolved_patch_suffix: string | null;
  upstream_reported_model: string | null;
  operation: RequestOperation;
  downstream_protocol: DownstreamProtocol;
  status: RequestRecordStatus;
  visibility: ResponseVisibility;
  error_code: RequestErrorCode | null;
  upstream_outcome: "NOT_DISPATCHED" | "SUCCEEDED" | "FAILED" | "INDETERMINATE";
  actual_response_mode: ActualResponseMode;
  upstream_http_status: number | null;
  received_at: number;
  persisted_at: number;
  total_duration_ms: number;
  request_transform_status: RequestTransformStatus;
  response_transform_status: RequestTransformStatus;
  upstream_request_sent_after_ms: number | null;
  first_response_body_after_ms: number | null;
  first_token_after_ms: number | null;
  primary_usage_flags: number;
  primary_token_lower_bound: string;
  primary_input_tokens: string;
  primary_output_tokens: string;
  primary_uncached_input_tokens: string;
  primary_cache_read_input_tokens: string;
  primary_cache_write_input_tokens: string;
  primary_input_images: string;
  primary_output_images: string;
  primary_pricing_currency_code: "USD" | "CNY" | null;
  wallet_currency_code: "USD" | "CNY" | null;
  primary_amount_picos: string;
  primary_wallet_amount_picos: string;
  primary_usd_amount_picos: string;
  primary_pricing_status: PricingStatus;
  primary_cost_status: PricingStatus;
  primary_wallet_settlement_status: WalletSettlementStatus;
  accounting_flags: number;
  pricing_flags: number;
  tool_count: number;
  totals: {
    usage: RequestUsageSummary;
    money: Record<"pricing" | "cost" | "wallet", RequestMoneyAmount[]>;
    pricing_status: PricingStatus;
    cost_status: PricingStatus;
    wallet_settlement_status: WalletSettlementStatus;
    wallet_amount_picos: string;
  };
  user_name: string;
  api_key_name: string | null;
  api_key_mask: string | null;
  diagnostic_actor: { user_id: string; name: string } | null;
  provider_name: string | null;
  provider_credential_mask: string | null;
  physical_model_name: string | null;
  upstream_model_name: string | null;
  logical_model_name: string | null;
  channel_type: ChannelType | null;
  request_source: "STANDARD" | "ADMIN_DIAGNOSTIC";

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
  diagnostic_cost_exemptions: Array<{ tool_ordinal: number | null; reason: import("./modelDiagnostics").DiagnosticCostExemption }>;
  detail: RequestTerminalDetail;
  billing: RequestBilling;
  tools: RequestToolDetail[];
  fx_facts: ({ fx_rate_fact_id: string } & Pick<FxRateFact, "source" | "rate_numerator" | "rate_denominator">)[];
  sensitive_content: import("./sensitiveContentSummary").SensitiveContentSummary | null;
}
export type DiagnosticAvailability = "COMPLETE" | "PARTIAL" | "UNAVAILABLE";
export type DiagnosticReadReason = "COLLECTION_FAILED" | "OBSERVATION_FAILED" | "MISSING_SAVED_DIAGNOSTIC" | "INVALID_SAVED_DIAGNOSTIC";
export interface TransformDiagnosticEvent {
  phase: TransformPhase;
  semantic_object: TransformSemanticUnit;
  action: "SUPPLEMENT" | "DROP" | "APPROXIMATE" | "MERGE" | "REJECT" | "ERROR" | "OBSERVATION_LIMIT";
  reason_code: TransformReasonCode;
  impact: "EQUIVALENT" | "SEMANTIC_LOSS" | "REJECTED" | "ERROR" | "OBSERVATION_ONLY";
  occurrence_count: string;
  parameters: {
    source_protocol?: DownstreamProtocol;
    target_protocol?: DownstreamProtocol;
    default_max_tokens?: number;
    input_count?: string;
    output_count?: string;
    observed_bytes?: string;
  };
}
export interface TransformDiagnosticSide {
  availability: DiagnosticAvailability;
  unavailable_reason: DiagnosticReadReason | null;
  events: TransformDiagnosticEvent[];
}
export interface RequestDiagnosticFacts {
  request_id: string;
  request_source: "STANDARD" | "ADMIN_DIAGNOSTIC";
  status: RequestRecordStatus;
  error_code: RequestErrorCode | null;
  request_transform_status: RequestTransformStatus;
  response_transform_status: RequestTransformStatus;
  detail: RequestTerminalDetail;
  transform: { request: TransformDiagnosticSide; response: TransformDiagnosticSide };
  sensitive_content: import("./sensitiveContentSummary").SensitiveContentSummary | null;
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
  body_representation: "EXACT_APPLICATION_BODY";
  storage_format: "GZIP" | null;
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
}

export interface RequestArtifactList {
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

export interface RequestRecordListParams {
  money_metric?: RequestMoneyMetric;
  has_pricing_adjustment?: boolean;
  view?: import("./operationsStatistics").OperationsView;
  grouping?: import("./operationsStatistics").OperationsGrouping;
  group_kind?: import("./operationsStatistics").OperationsGroupKind;
  group_id?: string;
  primary_model_id?: string;
  response_mode?: import("./operationsStatistics").OperationsResponseMode;
  source?: import("./operationsStatistics").OperationsTrafficSource;
  failure_category?: import("./operationsStatistics").OperationsFailureCategory;
  request_source?: "STANDARD" | "ADMIN_DIAGNOSTIC";
  request_transform_status?: RequestTransformStatus;
  response_transform_status?: RequestTransformStatus;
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
  error_code?: RequestErrorCode;
  received_at_from?: number;
  received_at_to?: number;
  total_duration_ms_min?: number;
  total_duration_ms_max?: number;
  cursor?: string;
  limit?: number;
  page?: number;
  page_size?: number;
  snapshot_at?: number;
}

// Transitional aliases are intentionally absent: consumers must use the
// RequestRecord nested contract and canonical request ID.
