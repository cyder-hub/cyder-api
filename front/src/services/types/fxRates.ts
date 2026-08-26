export type FxRateProvider = "ECB";
export type FxSourceHealth =
  | "MISSING"
  | "HEALTHY"
  | "STALE"
  | "FETCH_FAILED"
  | "MANUAL_OVERRIDE"
  | "DISABLED";
export type FxObservationKind = "AUTOMATIC" | "MANUAL";
export type FxRateDerivation = "DIRECT" | "INVERSE" | "TRIANGULATED";
export type FxRefreshOutcome = "DISABLED" | "SUCCEEDED" | "FAILED";

export interface FxSourceState {
  automatic_enabled: boolean;
  active_provider: FxRateProvider;
  pending_provider: FxRateProvider | null;
  manual_override: boolean;
  revision: number;
  last_attempt_at: number | null;
  last_success_at: number | null;
  last_error_code: string | null;
  updated_at: number;
}

export interface FxRateStatus {
  health: FxSourceHealth;
  stale_after_ms: number;
  stale_age_ms: number | null;
  latest_fact_id: number | null;
  latest_observation_id: number | null;
  source_state: FxSourceState;
}

export interface FxRateFact {
  id: number;
  observation_id: number;
  observation_kind: FxObservationKind;
  source: "ecb" | "manual";
  base_currency: string;
  quote_currency: string;
  rate_numerator: string;
  rate_denominator: string;
  derivation: FxRateDerivation;
  parent_fact_ids: number[];
  provider_date: string;
  published_at: number;
  fetched_at: number;
  effective_at: number;
  created_at: number;
  manual_reason: string | null;
}

export interface FxRateFactPage {
  items: FxRateFact[];
  next_cursor_created_at: number | null;
  next_cursor_id: number | null;
}

export interface ManualFxRatePayload {
  operation_id: string;
  base_currency: string;
  quote_currency: string;
  rate_picos: string;
  reason: string;
}

export interface ManualFxRateResult {
  created: boolean;
  observation_id: number;
  facts: FxRateFact[];
  status: FxRateStatus;
}

export interface FxRefreshResult {
  outcome: FxRefreshOutcome;
  created: boolean | null;
  observation_id: number | null;
  error_code: string | null;
  status: FxRateStatus;
}
