export type AccountCurrency = "CNY" | "USD";
export type CreditAccountStatus = "OPEN" | "CLOSED";
export type CreditAdjustmentOperation = "ADD" | "DEDUCT" | "SET_TO";
export type CreditReplenishmentMode = "FIXED_GRANT" | "TOP_UP_TO";
export type CreditReplenishmentInterval = "DAILY" | "WEEKLY" | "MONTHLY";
export type CreditTransactionKind =
  | "OPENING_GRANT"
  | "PERIODIC_GRANT"
  | "MANUAL_ADD"
  | "MANUAL_DEDUCT"
  | "MANUAL_SET"
  | "COST_DEBIT";

export type CreditConsumptionInterval = "HOUR" | "DAY";
export type CreditConsumptionSettlementState =
  | "SETTLED"
  | "ZERO_SETTLED"
  | "PARTIALLY_SETTLED"
  | "UNSETTLED"
  | "UNAVAILABLE";

export interface CreditConsumptionTimeRange {
  start_time: number;
  end_time: number;
}

export interface CreditConsumptionCoverage {
  settled_request_count: number;
  zero_settled_request_count: number;
  partially_settled_request_count: number;
  unsettled_request_count: number;
  unavailable_request_count: number;
}

export interface CreditConsumptionTrendPoint {
  bucket: {
    bucket_start_ms: number;
    bucket_end_ms: number;
    local_start: string;
    local_end: string;
    utc_offset_seconds: number;
    partial_start: boolean;
    partial_end: boolean;
  };
  amount_picos: string;
  debit_request_count: number;
  settlement_states: CreditConsumptionCoverage;
}

export interface CreditConsumptionAccount {
  api_key_id: number;
  credit_account_id: number;
  currency_code: AccountCurrency;
  amount_picos: string;
  debit_request_count: number;
  settlement_states: CreditConsumptionCoverage;
  trend: CreditConsumptionTrendPoint[];
}

export interface CreditConsumptionQueryRequest {
  range: CreditConsumptionTimeRange;
  timezone?: string | null;
  interval: CreditConsumptionInterval;
  api_key_ids: number[];
}

export interface CreditConsumptionQueryResponse {
  range: CreditConsumptionTimeRange;
  effective_timezone: string;
  interval: CreditConsumptionInterval;
  items: CreditConsumptionAccount[];
}

export interface CreditAccountSummary {
  id: number;
  currency_code: AccountCurrency;
  status: CreditAccountStatus;
  revision: number;
  balance_revision: number;
  available_amount_micros: number;
  available_sub_micro_nonzero: boolean;
  consumed_amount_micros: number;
  consumed_sub_micro_nonzero: boolean;
  is_negative: boolean;
  unknown_exposure_count: number;
  in_flight_count: number;
  replenishment_plan_revision: number | null;
  next_replenishment_at: number | null;
}

export interface CreditReplenishmentPlan {
  id: number;
  revision: number;
  enabled: boolean;
  version_id: number;
  version_no: number;
  schema_version: number;
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  timezone: string;
  grant_amount_micros: number | null;
  cap_amount_micros: number | null;
  target_amount_micros: number | null;
  amount_sub_micro_nonzero: boolean;
  cap_sub_micro_nonzero: boolean;
  effective_from: number;
  next_scheduled_at: number | null;
  created_at: number;
  updated_at: number;
}

export interface CreditAccountDetail extends CreditAccountSummary {
  api_key_id: number;
  replenishment_timezone: string;
  replenishment_plan: CreditReplenishmentPlan | null;
  created_at: number;
  updated_at: number;
  closed_at: number | null;
}

export interface CreditTransaction {
  id: number;
  kind: CreditTransactionKind;
  amount_micros: number;
  amount_sub_micro_nonzero: boolean;
  manager_operation_id: string | null;
  reason: string | null;
  request_record_id: number | null;
  request_id: string | null;
  replenishment_cycle_id: number | null;
  created_at: number;
}

export interface CreditTransactionPage {
  items: CreditTransaction[];
  next_cursor_created_at: number | null;
  next_cursor_id: number | null;
}

export interface CreditAdjustmentPayload {
  operation_id: string;
  operation: CreditAdjustmentOperation;
  amount_micros: number;
  reason: string;
}

export interface CreditAdjustmentResult {
  created: boolean;
  receipt: CreditAdjustmentReceipt;
  transaction: CreditTransaction | null;
  account: CreditAccountSummary;
}

export interface CreditAdjustmentReceipt {
  operation_id: string;
  operation: CreditAdjustmentOperation;
  requested_amount_micros: number;
  applied_delta_micros: number;
  applied_delta_sub_micro_nonzero: boolean;
  resulting_available_amount_micros: number;
  resulting_available_sub_micro_nonzero: boolean;
  balance_revision: number;
  reason: string;
  created_at: number;
}

export interface CreditCurrencyPayload {
  expected_revision: number;
  currency_code: AccountCurrency;
}

export interface CreditReplenishmentPlanCreatePayload {
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  grant_amount_micros: number | null;
  cap_amount_micros: number | null;
  target_amount_micros: number | null;
}

export interface CreditReplenishmentPlanPayload
  extends CreditReplenishmentPlanCreatePayload {
  expected_revision: number;
}

export interface ExpectedCreditPlanRevisionPayload {
  expected_revision: number;
}
