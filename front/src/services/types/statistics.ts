export interface StatisticsRange {
  start_ms: number;
  end_ms: number;
}

export interface StatisticsKnownQuantity {
  known_sum: string;
  known_samples: string;
  unknown_samples: string;
}

export interface StatisticsBucket {
  start_ms: number;
  end_ms: number;
  local_start: string;
  utc_offset_seconds: number;
  partial_start: boolean;
  partial_end: boolean;
}
