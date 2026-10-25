import type {
  ChannelApiId,
  ChannelType,
  DownstreamProtocol,
  RequestOperation,
  RequestRecordStatus,
  RequestTransformStatus,
  RequestErrorCode,
  RequestMoneyMetric,
  ResponseVisibility,
} from "@/services/types";
import type { OperationsView, OperationsGrouping, OperationsGroupKind, OperationsTrafficSource, OperationsResponseMode, OperationsFailureCategory } from "@/services/types/operationsStatistics";

export type AllValue = "ALL";
export type RequestedModelNamespaceFilter = "DIRECT" | "LOGICAL";
export type RequestedModelVariantFilter = "BASE" | "SUFFIX";

export interface RecordFilters {
  money_metric: RequestMoneyMetric;
  amount_min: string;
  amount_max: string;
  has_pricing_adjustment: AllValue | "true" | "false";
  view: AllValue | OperationsView;
  grouping: AllValue | OperationsGrouping;
  group_kind: AllValue | OperationsGroupKind;
  group_id: string;
  primary_model_id: string;
  response_mode: AllValue | OperationsResponseMode;
  source: AllValue | OperationsTrafficSource;
  failure_category: AllValue | OperationsFailureCategory;
  request_source: AllValue | "STANDARD" | "ADMIN_DIAGNOSTIC";
  request_transform_status: AllValue | RequestTransformStatus;
  response_transform_status: AllValue | RequestTransformStatus;
  request_id: string;
  client_request_id: string;
  user_id: string;
  api_key_id: string;
  provider_id: string;
  model_id: string;
  channel_type: AllValue | ChannelType;
  api_id: AllValue | ChannelApiId;
  provider_credential_id: string;
  logical_model_id: string;
  requested_model_namespace: AllValue | RequestedModelNamespaceFilter;
  requested_model_variant: AllValue | RequestedModelVariantFilter;
  operation: AllValue | RequestOperation;
  status: AllValue | RequestRecordStatus;
  downstream_protocol: AllValue | DownstreamProtocol;
  visibility: AllValue | ResponseVisibility;
  error_code: AllValue | RequestErrorCode;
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
  providerId?: string;
}
