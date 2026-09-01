import type {
  DownstreamProtocol,
  ExecutionStage,
  RequestOperation,
  RequestRecordStatus,
  RequestStreamMode,
  RequestedModelNamespace,
  RequestedModelVariant,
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
  logical_model_id: string;
  requested_model_namespace: AllValue | RequestedModelNamespace;
  requested_model_variant: AllValue | RequestedModelVariant;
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
  known_token_lower_bound_min: string;
  known_token_lower_bound_max: string;
}

export interface FilterOption {
  value: string;
  label: string;
}
