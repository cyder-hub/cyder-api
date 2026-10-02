export type SelfCreditCurrency = "USD" | "CNY";
export type SelfCreditTransactionKind = "OPENING_GRANT" | "PERIODIC_GRANT" | "MANUAL_ADD" | "MANUAL_DEDUCT" | "MANUAL_SET" | "COST_DEBIT";
export interface SelfCreditPlan {
  enabled: boolean;
  mode: "FIXED_GRANT" | "TOP_UP_TO";
  amount_picos: string;
  amount: string;
  cap_amount_picos: string | null;
  cap_amount: string | null;
  interval: "DAILY" | "WEEKLY" | "MONTHLY";
  timezone: string;
  next_scheduled_at: number | null;
}
export interface SelfCreditSummary {
  currency: SelfCreditCurrency;
  balance_picos: string;
  balance: string;
  as_of_ms: number;
  plan: SelfCreditPlan | null;
}
export interface SelfCreditTransaction {
  id: string;
  kind: SelfCreditTransactionKind;
  amount_picos: string;
  amount: string;
  currency: SelfCreditCurrency;
  created_at: number;
  request_id: string | null;
  cycle: { local_cycle_key: string; scheduled_at: number } | null;
}
export interface SelfCreditTransactions {
  items: SelfCreditTransaction[];
  next_cursor: string | null;
  as_of_ms: number;
  limit: number;
}
