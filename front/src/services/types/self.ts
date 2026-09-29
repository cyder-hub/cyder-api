/** Browser self-account contracts. Monetary quantities are decimal strings. */
export interface SelfOverview {
  balance: string;
  currency: "USD" | "CNY";
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  key_count: number;
  max_keys_per_user: number;
  visible_provider_count: number;
  visible_model_count: number;
  browser_origin: string | null;
}

export interface SelfHomeTotals {
  request_count: number;
  success_count: number;
  error_count: number;
  cancelled_count: number;
  input_tokens_known: string | null;
  input_tokens_unknown_samples: number;
  output_tokens_known: string | null;
  output_tokens_unknown_samples: number;
  wallet_currency: "USD" | "CNY";
  wallet_debit_known: string | null;
  wallet_debit_state: "NO_REQUESTS" | "KNOWN_LOWER_BOUND" | "UNKNOWN";
  wallet_debit_unknown_count: number;
}

export interface SelfHomeStatistics {
  timezone: string;
  snapshot_ms: number;
  today_start_ms: number;
  today_end_ms: number;
  granularity: "FIVE_MINUTE";
  projection: {
    mode: "READY" | "BUILDING" | "LAGGING";
    last_success_at: number | null;
    data_updated_at: number | null;
  };
  lifetime: SelfHomeTotals;
  today: SelfHomeTotals;
  trend: Array<{
    start_ms: number;
    end_ms: number;
    local_start: string;
    utc_offset_seconds: number;
    totals: SelfHomeTotals;
  }>;
}
