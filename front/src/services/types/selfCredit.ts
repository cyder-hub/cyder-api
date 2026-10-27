export type SelfCreditCurrency = "USD" | "CNY";
export type SelfCreditTransactionKind = "OPENING_GRANT" | "PERIODIC_GRANT" | "MANUAL_ADD" | "MANUAL_DEDUCT" | "MANUAL_SET" | "COST_DEBIT";
export interface SelfCreditPlan {
  enabled: boolean;
  mode: "FIXED_GRANT" | "TOP_UP_TO";
  amount_picos: string;
  cap_amount_picos: string | null;
  interval: "DAILY" | "WEEKLY" | "MONTHLY";
  timezone: string;
  next_scheduled_at: number | null;
}
export interface SelfCreditSummary {
  currency: SelfCreditCurrency;
  balance_picos: string;
  as_of_ms: number;
  plan: SelfCreditPlan | null;
}
export interface SelfCreditTransaction {
  id: string;
  kind: SelfCreditTransactionKind;
  amount_picos: string;
  currency: SelfCreditCurrency;
  created_at: number;
  request_id: string | null;
  cycle: SelfCreditCycle | null;
  balance_before_picos?: string;
  balance_after_picos?: string;
}
export interface SelfCreditTransactions {
  items: SelfCreditTransaction[];
  next_cursor: string | null;
  as_of_ms: number;
  limit: number;
}

export interface SelfCreditCycle {
  local_cycle_key: string;
  timezone: string;
  starts_at: number;
  ends_at: number;
}
export interface SelfCreditCycleEntry extends SelfCreditCycle {
  id: string;
  plan_version_id: string;
  balance_before_picos: string;
  amount_picos: string;
  currency: SelfCreditCurrency;
  execution_reason: "SCHEDULED" | "PLAN_ENABLED" | "USER_ENABLED";
  executed_at: number;
}
export interface SelfCreditCycles {
  items: SelfCreditCycleEntry[];
  next_cursor: string | null;
  as_of_ms: number;
  limit: number;
}
