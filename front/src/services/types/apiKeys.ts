import type {
  AccountCurrency,
  CreditAccountSummary,
  CreditReplenishmentPlanCreatePayload,
} from "./creditAccounts";

// ========== API Key Types ==========
export type ApiKeyAction = "ALLOW" | "DENY";
export type ApiKeyAclRuleScope = "PROVIDER" | "MODEL" | "LOGICAL_MODEL";

export interface ApiKeyAclRule {
  rule_order: number;
  effect: ApiKeyAction;
  target_kind: ApiKeyAclRuleScope;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled: boolean;
  note: string | null;
}

export interface ApiKeyItem {
  id: number;
  current_version_id: number;
  credential_id: number;
  revision: number;
  can_reveal: boolean;
  key_prefix: string;
  key_last4: string;
  name: string;
  description: string | null;
  default_action: ApiKeyAction;
  is_enabled: boolean;
  expires_at: number | null;
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  quota_daily_requests: number | null;
  quota_daily_tokens: number | null;
  quota_monthly_tokens: number | null;
  credit_account: CreditAccountSummary;
  created_at: number;
  updated_at: number;
  created_at_formatted?: string;
  updated_at_formatted?: string;
}

export interface ApiKeyDetail extends ApiKeyItem {
  acl_rules: ApiKeyAclRule[];
}

export interface ApiKeyReveal {
  id: number;
  credential_id: number;
  revision: number;
  name: string;
  key_prefix: string;
  key_last4: string;
  api_key: string;
  updated_at: number;
  can_reveal: boolean;
}

export interface ApiKeyCreateResponse {
  detail: ApiKeyDetail;
  reveal: ApiKeyReveal;
}

export interface ApiKeyRuntimeSnapshot {
  api_key_id: number;
  current_concurrency: number;
  current_minute_bucket: number | null;
  current_minute_request_count: number;
  day_bucket: number | null;
  daily_request_count: number;
  daily_known_token_lower_bound: number;
  daily_token_usage_gap_count: number;
  month_bucket: number | null;
  monthly_known_token_lower_bound: number;
  monthly_token_usage_gap_count: number;
}

export interface ApiKeyAclRulePayload {
  rule_order: number;
  effect: ApiKeyAction;
  target_kind: ApiKeyAclRuleScope;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled?: boolean;
  note?: string | null;
}

export interface ApiKeyCreatePayload {
  name: string;
  description?: string | null;
  default_action?: ApiKeyAction;
  is_enabled?: boolean;
  expires_at?: number | null;
  rate_limit_rpm?: number | null;
  max_concurrent_requests?: number | null;
  quota_daily_requests?: number | null;
  quota_daily_tokens?: number | null;
  quota_monthly_tokens?: number | null;
  acl_rules?: ApiKeyAclRulePayload[];
  credit_account: {
    currency_code: AccountCurrency;
    opening_balance_micros: number;
    replenishment_plan: CreditReplenishmentPlanCreatePayload | null;
  };
}

export interface ApiKeyUpdatePayload {
  expected_revision: number;
  name: string;
  description: string | null;
  default_action: ApiKeyAction;
  is_enabled: boolean;
  expires_at: number | null;
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  quota_daily_requests: number | null;
  quota_daily_tokens: number | null;
  quota_monthly_tokens: number | null;
  acl_rules: ApiKeyAclRulePayload[];
}

export interface ApiKeyRevisionCommand {
  expected_revision: number;
}

export interface ApiKeySetSecretPayload {
  api_key: string;
}
