import type { SelfCreditPlan } from "./selfCredit";
/** Browser self-account contracts. Monetary quantities are decimal strings. */
export interface SelfOverview {
  balance_picos: string;
  currency: "USD" | "CNY";
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  key_count: number;
  max_keys_per_user: number;
  visible_model_count: number;
  browser_origin: string | null;
  key_status: { total: number; active: number; expiring: number; next_expires_at: number | null };
  credit_plan: SelfCreditPlan | null;
}
