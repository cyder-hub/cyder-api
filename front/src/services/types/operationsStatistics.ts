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
export interface OperationsProjection {
  mode: "BUILDING" | "LAGGING" | "READY";
  rebuild_status: string;
  schema_epoch: number;
  pending_count: number;
  awaiting_usd_count: number;
  cursor_received_at: number | null;
  cursor_request_record_id: string | null;
  upper_received_at: number | null;
  upper_request_record_id: string | null;
  last_success_at: number | null;
  data_updated_at: number | null;
}
export interface OperationsOptions {
  schema_version: 1;
  definition: OperationsDefinition;
  timezone: string;
  snapshot_revision: string;
  projection: OperationsProjection;
  range: import("./statistics").StatisticsRange;
  kind: NonNullable<OperationsOptionsRequest["kind"]>;
  total: number;
  limit: number;
  offset: number;
  items: { id: string; name: string | null }[];
}

export interface OperationsQualityQuantile {
  lower_ms:number; upper_ms:number | null; overflow:boolean;
  sample_count:number; rank:number; unstable:boolean;
}
export interface OperationsQualityMetric {
  valid_samples:number; missing_samples:number; not_applicable_samples:number;
  sum_ms:string; min_ms:number | null; max_ms:number | null;
  mean_ms:{numerator:string;denominator:string} | null;
  p95:OperationsQualityQuantile | null; p99:OperationsQualityQuantile | null;
}
export interface OperationsGapCounts {
  unpriced:number; unknown_usage:number; missing_fx:number; pending_settlement:number;
  uncertain_settlement:number; pending_projection:number; unclassified_policy:number;
}
export interface OperationsMoneyTotals {
  source_picos:Record<string,string>; known_usd_picos:string; usd_value_picos:string | null;
  known_source_components:number; known_usd_components:number; unknown_amount_components:number;
  excluded_components:number; affected_requests:number; affected_components:number;
  request_gaps:OperationsGapCounts; component_gaps:OperationsGapCounts; complete:boolean;
}
export interface OperationsWalletTotals {
  currencies:Record<string,{known_debit_picos:string;known_requests:number;unknown_requests:number;pending_requests:number;partial_requests:number}>;
  unknown_requests:number; pending_requests:number; excluded_requests:number;
}
export interface OperationsTotals {
  requests:{total:number;success:number;error:number;cancelled:number};
  component_count:number;
  tokens:import("./statistics").StatisticsTokenTotals;
  quantities:{key:{measure:string;direction:string;modality:string;cache:string;purpose:string;scope:string};quantity:import("./statistics").StatisticsKnownQuantity}[];
  valuation:OperationsMoneyTotals; cost:OperationsMoneyTotals;
  wallet:OperationsWalletTotals | null; wallet_usd:OperationsMoneyTotals | null;
  quality:{
    scope:"PARENT_REQUEST"; definition:OperationsDefinition;
    total_duration:OperationsQualityMetric; first_response:OperationsQualityMetric; ttft:OperationsQualityMetric;
    output_rate:{output_tokens:string;interval_ms:string;valid_samples:number;missing_samples:number;not_applicable_samples:number;tokens_per_second:{numerator:string;denominator:string} | null};
    invalid_timing_count:number; upstream_429_count:number; upstream_availability_failure_count:number;
  };
}
export interface OperationsPeriod {
  range:import("./statistics").StatisticsRange;
  coverage_complete:boolean;
  coverage:{retained_from_ms:number | null;projected_from_ms:number | null;projected_through_ms:number | null;state:"BUILDING"|"LAGGING"|"READY";definition:OperationsDefinition | null};
  projection:OperationsProjection; totals:OperationsTotals;
  trend:{bucket:import("./statistics").StatisticsBucket;totals:OperationsTotals}[];
}
export interface OperationsChange {
  absolute:{negative:boolean;magnitude:string} | null;
  relative:{change:{negative:boolean;magnitude:string};baseline:string} | null;
  unavailable:"INCOMPLETE_COVERAGE" | "MISSING_METRIC" | "ZERO_BASELINE" | null;
}
export interface OperationsStatisticsPage {
  schema_version:1; definition:OperationsDefinition; timezone:string; snapshot_ms:number; snapshot_revision:string;
  view:OperationsView; grouping:OperationsGrouping; metric:import("./statistics").StatisticsMoneyMetric; filters:OperationsFilters;
  granularity:import("./statistics").StatisticsGranularity;
  resources:{providers:number;models:number;users:number;enabled_users:number};
  lifetime:{request_count:number;success_count:number;error_count:number;cancelled_count:number;uncached_input_sum:string;cache_write_input_sum:string;cache_read_input_sum:string;output_sum:string;cache_ratio_read_sum:string;cache_ratio_input_sum:string;cache_ratio_valid_count:number};
  current:OperationsPeriod; previous:OperationsPeriod | null;
  comparison:{comparable:boolean;reasons:("PREVIOUS_UNAVAILABLE"|"RETAINED_HISTORY_MISSING"|"PROJECTION_MISSING"|"BUILDING"|"LAGGING"|"DEFINITION_UNKNOWN"|"DEFINITION_MISMATCH")[];previous_unavailable:"BEFORE_EPOCH"|"EMPTY_CALENDAR_PERIOD"|null;length_differs:boolean;adjustments:{ambiguous_offset_resolved:boolean;nonexistent_time_shifted:boolean;end_clamped_to_period:boolean;length_differs:boolean};requests:OperationsChange;output_tokens:OperationsChange;known_usd_picos:OperationsChange};
  models:{total:number;limit:number;offset:number;order:OperationsOrder;items:OperationsModelRow[]};
}
export interface OperationsModelRow {group:{kind:OperationsGroupKind;id:string|null};name:string|null;current:OperationsTotals;previous:OperationsTotals|null}
export type OperationsOrder = "REQUESTS" | "OUTPUT_TOKENS" | "MONEY";
export interface OperationsUsageRequest {
  range?:import("./statistics").StatisticsRange; preset?:import("./statistics").StatisticsPreset;
  view?:OperationsView; grouping?:OperationsGrouping; metric?:import("./statistics").StatisticsMoneyMetric;
  filters?:OperationsFilters; model_page?:{limit?:number;offset?:number};order?:OperationsOrder;expected_definition?:OperationsDefinition;
}
export interface OperationsHomeRequest {
  metric?:"VALUATION"|"COST";view?:OperationsView;grouping?:OperationsGrouping;
  model_page?:{limit?:number;offset?:number};order?:OperationsOrder;expected_definition?:OperationsDefinition;
}
