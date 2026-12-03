export type FxSourceHealth =
  | "MISSING" | "NOT_REFRESHED" | "HEALTHY" | "STALE"
  | "FETCH_FAILED" | "MANUAL_OVERRIDE" | "DISABLED";
export type FxRefreshOutcome = "UNCHANGED" | "DISABLED" | "DISCARDED" | "SUCCEEDED" | "FAILED";

export interface FxStatePair {
  expected_revision: number;
  expected_fact_id: number | null;
}

export interface FxRateStatus {
  health: FxSourceHealth;
  automatic_enabled: boolean;
  revision: number;
  current_fact_id: number | null;
  updated_at: number;
  last_attempt_at: number | null;
  last_success_at: number | null;
  last_error_code: string | null;
  stale_after_ms: number;
  stale_age_ms: number | null;
}

export interface FxRateFact {
  id: number;
  base_currency: "USD";
  quote_currency: "CNY";
  rate_numerator: string;
  rate_denominator: string;
  source: "ECB" | "MANUAL" | "PRESET";
  provider_date: string | null;
  manual_reason: string | null;
  effective_at: number;
}

export interface FxRateFactPage {
  items: FxRateFact[];
  next_cursor_effective_at: number | null;
  next_cursor_id: number | null;
}

export interface FxCurrentRates {
  as_of: number;
  current: FxRateFact | null;
  inverse: { rate_numerator: string; rate_denominator: string } | null;
}

export interface ManualFxRatePayload extends FxStatePair {
  rate_picos: string;
  reason?: string;
}

export interface ManualFxRateResult {
  created: boolean;
  changed: boolean;
  fact: FxRateFact;
  status: FxRateStatus;
}

export interface FxRefreshResult {
  outcome: FxRefreshOutcome;
  created: boolean | null;
  fact_id: number | null;
  error_code: string | null;
  status: FxRateStatus;
}
