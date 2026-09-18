import type {
  ChannelApiId,
  ChannelType,
  DownstreamProtocol,
  ExecutionStage,
  RequestOperation,
  RequestRecordStatus,
  RequestStreamMode,
  RequestedModelNamespace,
  RequestedModelVariant,
  ResponseVisibility,
  TransformAction,
  TransformDiagnosticOutcome,
  TransformFailureOrigin,
  TransformIssueOutcome,
  TransformReasonCode,
  TransformSegment,
  UpstreamProtocol,
} from "@/services/types";

export type AllValue = "ALL";
export type NullPredicateValue = "NULL" | "NOT_NULL";

export interface RecordFilters {
  request_id: string;
  client_request_id: string;
  api_key_id: string;
  provider_id: string;
  model_id: string;
  channel_type: AllValue | ChannelType;
  api_id: AllValue | ChannelApiId;
  provider_credential_id: string;
  logical_model_id: string;
  requested_model_namespace: AllValue | RequestedModelNamespace;
  requested_model_variant: AllValue | RequestedModelVariant;
  operation: AllValue | RequestOperation;
  status: AllValue | RequestRecordStatus;
  stream_mode: AllValue | RequestStreamMode;
  downstream_protocol: AllValue | DownstreamProtocol;
  upstream_protocol: AllValue | NullPredicateValue | UpstreamProtocol;
  terminal_stage: AllValue | ExecutionStage;
  visibility: AllValue | ResponseVisibility;
  error_code: string;
  received_at_from: string;
  received_at_to: string;
  total_duration_ms_min: string;
  total_duration_ms_max: string;
  known_token_lower_bound_min: string;
  known_token_lower_bound_max: string;
  transform_outcome: AllValue | TransformDiagnosticOutcome;
  transform_segment: AllValue | TransformSegment;
  transform_issue_outcome: AllValue | TransformIssueOutcome;
  transform_action: AllValue | TransformAction;
  transform_reason_code: AllValue | TransformReasonCode;
  transform_failure_origin:
    | AllValue
    | NullPredicateValue
    | TransformFailureOrigin;
}

export interface FilterOption {
  value: string;
  label: string;
  providerId?: string;
}
