import type {
  AccountCurrency,
  CreditAdjustmentOperation,
  CreditReplenishmentInterval,
  CreditReplenishmentMode,
  CreditReplenishmentPlan,
} from "./creditAccounts";

export interface UserWallet {
  account_id: number;
  currency_code: AccountCurrency;
  status: "OPEN" | "CLOSED";
  revision: number;
  balance_revision: number;
  available_amount_micros: number;
  available_sub_micro_nonzero: boolean;
  consumed_amount_micros: number;
  consumed_sub_micro_nonzero: boolean;
  unknown_exposure_count: number;
  is_negative: boolean;
}

export interface User {
  id: number;
  username: string;
  nickname: string;
  role: "admin" | "manager" | "user";
  has_password: boolean;
  credential_revision: number;
  is_enabled: boolean;
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
  revision: number;
  policy_revision: number;
  created_at: number;
  updated_at: number;
  wallet: UserWallet;
}

export interface UserPage { items: User[]; total: number }
export interface UserSearch {
  name?: string;
  key_mask?: string;
  limit: number;
  offset: number;
}
export interface CreateUserPayload {
  username: string;
  nickname: string;
  currency_code: AccountCurrency;
  opening_balance_micros: number;
}
export interface UserDefaults { default_currency: AccountCurrency }
export interface CreatedUser { user: User; password: string }
export interface ResetUserPasswordResult { user_id: number; credential_revision: number; password: string }
export interface ExpectedUserSecurityRevisions {
  expected_revision: number;
  expected_credential_revision: number;
}
export interface UserSecurityMutationResult {
  user_id: number;
  role: "manager" | "user";
  changed: boolean;
  revision: number;
  credential_revision: number;
  revoked_sessions: number;
}
export interface UpdateUserPayload {
  expected_revision: number;
  expected_policy_revision: number;
  nickname: string;
  is_enabled: boolean;
  rate_limit_rpm: number | null;
  max_concurrent_requests: number | null;
}

export interface UserWalletAdjustmentPayload {
  operation_id: string;
  operation: CreditAdjustmentOperation;
  amount_micros: number;
  reason: string;
}
export interface UserWalletAdjustment {
  operation_id: string;
  created: boolean;
  applied_delta_micros: number;
  resulting_available_amount_micros: number;
  wallet: UserWallet;
}

export interface UserPlanPayload {
  mode: CreditReplenishmentMode;
  interval: CreditReplenishmentInterval;
  grant_amount_micros: number | null;
  cap_amount_micros: number | null;
  target_amount_micros: number | null;
}

export interface UserKey {
  id: number;
  user_id: number;
  name: string;
  description: string | null;
  revision: number;
  credential_id: number;
  key_mask: string;
  is_enabled: boolean;
  expires_at: number | null;
  can_reveal: boolean;
}
export interface UserKeyPage { items: UserKey[]; total: number }
export interface UserKeyOption {
  key: UserKey;
  owner: Pick<User, "id" | "username" | "nickname" | "is_enabled">;
}
export interface UserKeyDetail { key: UserKey }
export interface UserKeyIssued { key: UserKey; api_key: string }
export interface CreateUserKeyPayload {
  name: string;
  description: string | null;
  is_enabled: boolean;
  expires_at: number | null;
}
export interface UpdateUserKeyPayload extends CreateUserKeyPayload {
  expected_revision: number;
}
export type UserPlan = CreditReplenishmentPlan;
