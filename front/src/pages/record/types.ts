import type {
  DownstreamProtocol,
  ExecutionStage,
  RequestOperation,
  RequestRecordStatus,
  RequestStreamMode,
  ResponseVisibility,
  UpstreamProtocol,
} from "@/services/types";

export type AllValue = "ALL";

export interface RecordFilters {
  request_id: string;
  client_request_id: string;
  api_key_id: string;
  provider_id: string;
  model_id: string;
  source_id: string;
  provider_key_id: string;
  operation: AllValue | RequestOperation;
  status: AllValue | RequestRecordStatus;
  stream_mode: AllValue | RequestStreamMode;
  downstream_protocol: AllValue | DownstreamProtocol;
  upstream_protocol: AllValue | UpstreamProtocol;
  terminal_stage: AllValue | ExecutionStage;
  visibility: AllValue | ResponseVisibility;
  error_code: string;
  received_at_from: string;
  received_at_to: string;
  total_duration_ms_min: string;
  total_duration_ms_max: string;
  total_tokens_min: string;
  total_tokens_max: string;
  estimated_cost_nanos_min: string;
  estimated_cost_nanos_max: string;
}

export interface FilterOption {
  value: string;
  label: string;
}
