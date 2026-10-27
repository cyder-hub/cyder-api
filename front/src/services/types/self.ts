import type { SelfCreditPlan } from "./selfCredit";
/** Browser self-account contracts. Monetary quantities are decimal strings. */
export interface SelfOverview {
  balance_picos: string;
  currency: "USD" | "CNY";
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  key_count: number;
  max_keys_per_user: number;
  visible_provider_count: number;
  visible_model_count: number;
  browser_origin: string | null;
  key_status: { total: number; active: number; expiring: number; next_expires_at: number | null };
  credit_plan: SelfCreditPlan | null;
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
  wallet_debit_complete: boolean;
}

export interface SelfHomeStatistics {
  timezone: string;
  snapshot_ms: number;
  today_start_ms: number;
  today_end_ms: number;
  granularity: "FIVE_MINUTE";
  query_complete: boolean;
  lifetime: SelfHomeTotals;
  today: SelfHomeTotals;
  previous: SelfHomeTotals | null;
  previous_range: { start_ms: number; end_ms: number } | null;
  comparison_adjusted: boolean;
  performance: {
    average_ttft_ms: string | null;
    average_duration_ms: string | null;
    output_tokens_per_second: string | null;
    ttft_samples: number;
    duration_samples: number;
    output_rate_samples: number;
  };
  trend: Array<{
    start_ms: number;
    end_ms: number;
    local_start: string;
    utc_offset_seconds: number;
    totals: SelfHomeTotals;
  }>;
}
