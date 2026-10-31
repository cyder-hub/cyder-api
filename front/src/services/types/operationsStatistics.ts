export const OPERATIONS_VIEWS = ["REQUEST", "COMPONENT"] as const;
export const OPERATIONS_GROUPINGS = ["PHYSICAL", "LOGICAL"] as const;
export const OPERATIONS_GROUP_KINDS = ["PHYSICAL", "LOGICAL", "PHYSICAL_DIRECT", "UNKNOWN"] as const;
export const OPERATIONS_TRAFFIC_SOURCES = ["TRAFFIC", "FORMAL_DIAGNOSTIC", "UNKNOWN"] as const;
export const OPERATIONS_RESPONSE_MODES = ["NOT_FORMED", "NON_STREAMING", "STREAMING"] as const;
export const OPERATIONS_FAILURE_CATEGORIES = [
  "IDENTITY", "AUTHORIZATION", "USER_RATE_LIMIT", "USER_CONCURRENCY", "USER_QUOTA", "BALANCE",
  "REQUEST", "CONFIGURATION", "TRANSFORM", "NETWORK", "UPSTREAM_AUTHENTICATION", "UPSTREAM_RATE_LIMIT",
  "UPSTREAM_TIMEOUT", "UPSTREAM_INCOMPLETE_RESPONSE", "UPSTREAM_SERVICE", "UPSTREAM_REQUEST",
  "UPSTREAM_UNEXPECTED_STATUS", "CANCELLED", "PERSISTENCE", "CAPACITY", "DOWNSTREAM_SEND",
  "SENSITIVE_CONTENT", "GATEWAY", "UNKNOWN",
] as const;
export type OperationsView = typeof OPERATIONS_VIEWS[number];
export type OperationsGrouping = typeof OPERATIONS_GROUPINGS[number];
export type OperationsGroupKind = typeof OPERATIONS_GROUP_KINDS[number];
export type OperationsTrafficSource = typeof OPERATIONS_TRAFFIC_SOURCES[number];
export type OperationsResponseMode = typeof OPERATIONS_RESPONSE_MODES[number];
export type OperationsFailureCategory = typeof OPERATIONS_FAILURE_CATEGORIES[number];

export interface OperationsFilters {
  user_id?: string | null;
  api_key_id?: string | null;
  physical_model_id?: string | null;
  primary_model_id?: string | null;
  logical_model_id?: string | null;
  provider_id?: string | null;
  channel_api?: import("./index").ChannelApiId | null;
  protocol?: import("./records").DownstreamProtocol | null;
  operation?: import("./records").RequestOperation | null;
  status?: import("./records").RequestRecordStatus | null;
  response_mode?: OperationsResponseMode | null;
  source?: OperationsTrafficSource | null;
  failure_category?: OperationsFailureCategory | null;
}
export interface OperationsOutputRate {
  output_tokens:string; interval_ms:string; valid_samples:string; missing_samples:string; not_applicable_samples:string;
  tokens_per_second:{numerator:string;denominator:string} | null;
}
