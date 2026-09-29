// User wallet and replenishment contracts shared by the current console.
export type AccountCurrency = "CNY" | "USD";
export type CreditAdjustmentOperation = "ADD" | "DEDUCT" | "SET_TO";
export type CreditReplenishmentMode = "FIXED_GRANT" | "TOP_UP_TO";
export type CreditReplenishmentInterval = "DAILY" | "WEEKLY" | "MONTHLY";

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
