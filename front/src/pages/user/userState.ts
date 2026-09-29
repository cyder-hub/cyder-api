import type { UserSearch, UpdateUserPayload } from "@/services/types/users";

export const USER_PAGE_SIZE = 20;
export const USERNAME_PATTERN = /^[a-z0-9_-]{1,64}$/;

export function parseOptionalPositiveInteger(value: string): number | null {
  if (value === "") return null;
  if (!/^[1-9]\d*$/.test(value)) throw new Error("INVALID_LIMIT");
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number > 2_147_483_647) throw new Error("INVALID_LIMIT");
  return number;
}

export function buildUserUpdate(input: {
  revision: number; nickname: string; isEnabled: boolean; rpm: string; concurrency: string;
}): UpdateUserPayload {
  if (!input.nickname.trim()) throw new Error("INVALID_NICKNAME");
  return {
    expected_revision: input.revision,
    nickname: input.nickname,
    is_enabled: input.isEnabled,
    rate_limit_rpm: parseOptionalPositiveInteger(input.rpm),
    max_concurrent_requests: parseOptionalPositiveInteger(input.concurrency),
  };
}

export function userSearchParams(mode: "name" | "prefix" | "last4", term: string, page: number): UserSearch {
  const value = term.trim();
  return {
    ...(value ? { [mode === "name" ? "name" : mode === "prefix" ? "key_prefix" : "key_last4"]: value } : {}),
    limit: USER_PAGE_SIZE,
    offset: Math.max(0, page) * USER_PAGE_SIZE,
  };
}
import type { AccountCurrency } from "@/services/types/creditAccounts";
import type { User } from "@/services/types/users";

export function validatedDefaultCurrency(value: unknown): AccountCurrency {
  if (value === "USD" || value === "CNY") return value;
  throw new Error("INVALID_DEFAULT_CURRENCY");
}

export function exactUsernameMatch(users: User[], username: string): User | null {
  return users.find((user) => user.username === username) ?? null;
}
