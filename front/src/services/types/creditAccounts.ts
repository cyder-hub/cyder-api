// User wallet and replenishment contracts shared by the current console.
export type AccountCurrency = "CNY" | "USD";
export type CreditAdjustmentOperation = "ADD" | "DEDUCT" | "SET_TO";
export type CreditReplenishmentMode = "FIXED_GRANT" | "TOP_UP_TO";
export type CreditReplenishmentInterval = "DAILY" | "WEEKLY" | "MONTHLY";

export interface CreditReplenishmentPlan {
  user_id: number;
  current_version_id: number;
  revision: number;
  enabled: boolean;
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  timezone: string;
  amount_picos: string;
  cap_amount_picos: string | null;
  last_processed_cycle_key: string | null;
  next_scheduled_at: number | null;
  version_created_at: number;
  created_at: number;
  updated_at: number;
}

export interface CreditAdjustmentPayload {
  operation_id: string;
  operation: CreditAdjustmentOperation;
  amount_micros: number;
  reason: string;
}

export interface CreditReplenishmentPlanCreatePayload {
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  grant_amount_micros: number | null;
  cap_amount_micros: number | null;
  target_amount_micros: number | null;
}
