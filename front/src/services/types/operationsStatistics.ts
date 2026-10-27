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

export interface OperationsDefinition {
  statistics_epoch: number;
  quality_version: number;
  histogram_version: number;
}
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
export interface OperationsOptionsRequest {
  range?: import("./statistics").StatisticsRange;
  preset?: import("./statistics").StatisticsPreset;
  view?: OperationsView;
  grouping?: OperationsGrouping;
  metric?: import("./statistics").StatisticsMoneyMetric;
  filters?: OperationsFilters;
  kind?: "PROVIDER" | "PHYSICAL" | "PRIMARY" | "LOGICAL" | "USER" | "API_KEY";
  page?: { limit?: number; offset?: number };
  search?: string;
  expected_definition?: OperationsDefinition;
}
export interface OperationsOptions {
  schema_version: 1;
  definition: OperationsDefinition;
  timezone: string;
  range: import("./statistics").StatisticsRange;
  kind: NonNullable<OperationsOptionsRequest["kind"]>;
  total: number;
  limit: number;
  offset: number;
  items: { id: string; name: string | null }[];
}

export interface OperationsQualityQuantile {
  lower_ms:number; upper_ms:number | null; overflow:boolean;
  sample_count:string; rank:string; unstable:boolean;
}
export interface OperationsQualityMetric {
  valid_samples:string; missing_samples:string; not_applicable_samples:string;
  sum_ms:string; min_ms:number | null; max_ms:number | null;
  mean_ms:{numerator:string;denominator:string} | null;
  p95:OperationsQualityQuantile | null; p99:OperationsQualityQuantile | null;
}
export interface OperationsOutputRate {
  output_tokens:string; interval_ms:string; valid_samples:string; missing_samples:string; not_applicable_samples:string;
  tokens_per_second:{numerator:string;denominator:string} | null;
}
export interface OperationsGapCounts { unpriced:string; unknown_usage:string; uncertain_settlement:string }
export interface OperationsMoneyTotals {
  source_picos:Record<string,string>; known_usd_picos:string; usd_value_picos:string | null;
  known_source_components:string; known_usd_components:string; unknown_amount_components:string;
  excluded_components:string; affected_requests:string; affected_components:string;
  request_gaps:OperationsGapCounts; component_gaps:OperationsGapCounts; complete:boolean;
}
export interface OperationsWalletTotals {
  currencies:Record<string,{known_debit_picos:string;known_requests:string;unknown_requests:string;partial_requests:string}>;
  unknown_requests:string; excluded_requests:string;
}
export interface OperationsUsageTotals {
  known_token_lower_bound:import("./statistics").StatisticsKnownQuantity;
  input_tokens:import("./statistics").StatisticsKnownQuantity;
  cache_read_input_tokens:import("./statistics").StatisticsKnownQuantity;
  output_tokens:import("./statistics").StatisticsKnownQuantity;
  input_images:import("./statistics").StatisticsKnownQuantity;
  output_images:import("./statistics").StatisticsKnownQuantity;
  cache_ratio:{read_tokens:string;total_input_tokens:string;valid_samples:string};
}
export interface OperationsTotals {
  requests:{total:string;success:string;error:string;cancelled:string};
  owner_count:string; usage:OperationsUsageTotals;
  tokens:import("./statistics").StatisticsTokenTotals;
  quantities:{key:{measure:string;direction:string;modality:string;cache_kind:string;purpose:string};quantity:import("./statistics").StatisticsKnownQuantity}[];
  valuation:OperationsMoneyTotals; cost:OperationsMoneyTotals;
  wallet:OperationsWalletTotals | null; wallet_usd:OperationsMoneyTotals;
  quality:{
    scope:"PARENT_REQUEST"; definition:OperationsDefinition;
    total_duration:OperationsQualityMetric; first_response:OperationsQualityMetric; ttft:OperationsQualityMetric;
    generation_output_rate:OperationsOutputRate; end_to_end_output_rate:OperationsOutputRate;
    invalid_timing_count:string; upstream_429_count:string; upstream_availability_failure_count:string;
  };
}
export interface OperationsPeriod {
  range:import("./statistics").StatisticsRange;
  query_complete:boolean;
  totals:OperationsTotals;
  trend:{bucket:import("./statistics").StatisticsBucket;totals:OperationsTotals}[];
}
export interface OperationsChange {
  absolute:{negative:boolean;magnitude:string} | null;
  relative:{change:{negative:boolean;magnitude:string};baseline:string} | null;
  unavailable:"INCOMPLETE_COVERAGE" | "MISSING_METRIC" | "ZERO_BASELINE" | null;
}
export interface OperationsStatisticsPage {
  schema_version:1; definition:OperationsDefinition; timezone:string; snapshot_ms:number;
  view:OperationsView; grouping:OperationsGrouping; metric:import("./statistics").StatisticsMoneyMetric; filters:OperationsFilters;
  granularity:import("./statistics").StatisticsGranularity;
  resources:{providers:number;models:number;logical_models:number;rate_cards:number;user_groups:number;users:number;enabled_users:number};
  lifetime:{request_count:string;success_count:string;error_count:string;cancelled_count:string;input_sum:string;known_token_lower_bound:string;cache_read_input_sum:string;output_sum:string;cache_ratio_read_sum:string;cache_ratio_input_sum:string;cache_ratio_valid_count:string};
  include_usage_details:boolean;
  current:OperationsPeriod; previous:OperationsPeriod | null;
  comparison:{comparable:boolean;reasons:"PREVIOUS_UNAVAILABLE"[];previous_unavailable:"BEFORE_EPOCH"|"EMPTY_CALENDAR_PERIOD"|null;length_differs:boolean;adjustments:{ambiguous_offset_resolved:boolean;nonexistent_time_shifted:boolean;end_clamped_to_period:boolean;length_differs:boolean};requests:OperationsChange;output_tokens:OperationsChange;known_usd_picos:OperationsChange};
  models:{total:number;limit:number;offset:number;order:OperationsOrder;items:OperationsModelRow[]};
}
export interface OperationsModelRow {group:{kind:OperationsGroupKind;id:string|null};name:string|null;current:OperationsTotals;previous:OperationsTotals|null}
export type OperationsOrder = "REQUESTS" | "OUTPUT_TOKENS" | "MONEY";
export interface OperationsUsageRequest {
  range?:import("./statistics").StatisticsRange; preset?:import("./statistics").StatisticsPreset;
  view?:OperationsView; grouping?:OperationsGrouping; metric?:import("./statistics").StatisticsMoneyMetric;
  filters?:OperationsFilters; model_page?:{limit?:number;offset?:number};order?:OperationsOrder;include_usage_details?:boolean;expected_definition?:OperationsDefinition;
}
export interface OperationsHomeRequest {
  metric?:"VALUATION"|"COST";view?:OperationsView;grouping?:OperationsGrouping;
  model_page?:{limit?:number;offset?:number};order?:OperationsOrder;expected_definition?:OperationsDefinition;
}
