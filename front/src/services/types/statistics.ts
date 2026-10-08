export type StatisticsPreset =
  | "TODAY"
  | "YESTERDAY"
  | "THIS_WEEK"
  | "LAST_SEVEN_DAYS"
  | "LAST_THIRTY_DAYS"
  | "THIS_MONTH"
  | "LAST_MONTH";

export type StatisticsGranularity = "FIVE_MINUTE" | "HOUR" | "DAY" | "MONTH";
export type StatisticsMoneyMetric = "VALUATION" | "COST" | "WALLET_DEBIT";
export type StatisticsEntityKind = "PROVIDER" | "MODEL" | "USER";

export interface StatisticsRange {
  start_ms: number;
  end_ms: number;
}

export type StatisticsFilters = import("./operationsStatistics").OperationsFilters;
export interface StatisticsEntityOption { id:string; name:string | null }
export interface StatisticsContext {
  operations_definition: import("./operationsStatistics").OperationsDefinition;
  timezone:string; server_time_ms:number; max_range_days:number; max_points:number;
  presets:StatisticsPreset[]; granularities:StatisticsGranularity[];
}

export type StatisticsResolveRequest =
  | { kind: "PRESET"; preset: StatisticsPreset }
  | {
      kind: "CUSTOM";
      start_local: string;
      end_local: string;
      start_offset_seconds?: number | null;
      end_offset_seconds?: number | null;
    };

export interface StatisticsResolvedRange {
  timezone: string;
  snapshot_ms: number;
  range: StatisticsRange;
  granularity: StatisticsGranularity;
  point_count: number;
}

export interface StatisticsRangeFieldError {
  field: string;
  reason: string;
  allowed_offsets_seconds?: [number, number];
}

export interface StatisticsKnownQuantity {
  known_sum: string;
  known_samples: number;
  unknown_samples: number;
}

export interface StatisticsTokenTotals {
  uncached_input: StatisticsKnownQuantity;
  cache_write_input: StatisticsKnownQuantity;
  cache_read_input: StatisticsKnownQuantity;
  output: StatisticsKnownQuantity;
  input_known_lower_bound: string;
  total_known_lower_bound: string;
  cache_ratio: {
    read_tokens: string;
    total_input_tokens: string;
    valid_components: number;
  };
}

export type StatisticsMoneySummary = import("./operationsStatistics").OperationsMoneyTotals;

export interface StatisticsBucket {
  start_ms: number;
  end_ms: number;
  local_start: string;
  utc_offset_seconds: number;
  partial_start: boolean;
  partial_end: boolean;
}

export type StatisticsPage = import("./operationsStatistics").OperationsStatisticsPage;
export type StatisticsUsageRequest = import("./operationsStatistics").OperationsUsageRequest;
