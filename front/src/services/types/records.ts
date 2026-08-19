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
