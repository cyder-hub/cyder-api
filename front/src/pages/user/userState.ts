import axios from "axios";
import type { UserSearch, UpdateUserPayload } from "@/services/types/users";

export const USER_PAGE_SIZE = 20;
export const USERNAME_PATTERN = /^[a-z0-9_-]{1,64}$/;

/** User update has no unique editable name; its legacy 1101 response is CAS. */
export function isUserEditConflict(error: unknown): boolean {
  const response = (error as { response?: { status?: number; data?: { code?: number } } } | null)?.response;
  return response?.status === 409 || response?.status === 400 && response.data?.code === 1101;
}

export function parseOptionalPositiveInteger(value: string): number | null {
  if (value === "") return null;
  if (!/^[1-9]\d*$/.test(value)) throw new Error("INVALID_LIMIT");
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number > 2_147_483_647) throw new Error("INVALID_LIMIT");
  return number;
}

export function buildUserUpdate(input: {
  revision: number; policyRevision: number; nickname: string; isEnabled: boolean; rpm: string; concurrency: string;
}): UpdateUserPayload {
  if (!input.nickname.trim()) throw new Error("INVALID_NICKNAME");
  return {
    expected_revision: input.revision,
    expected_policy_revision: input.policyRevision,
    nickname: input.nickname,
    is_enabled: input.isEnabled,
    rate_limit_rpm: parseOptionalPositiveInteger(input.rpm),
    max_concurrent_requests: parseOptionalPositiveInteger(input.concurrency),
  };
}

export function userSearchParams(mode: "name" | "mask", term: string, page: number): UserSearch {
  const value = term.trim();
  return {
    ...(value ? { [mode === "name" ? "name" : "key_mask"]: value } : {}),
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

export function committedUserReceipt(error: unknown): { id: number; revision: number } | null {
  if (!axios.isAxiosError(error) || error.response?.status !== 503) return null;
  const data = error.response.data;
  if (data?.code !== 1547 || data?.symbol !== "USER_COMMITTED_RESULT_UNAVAILABLE" || data?.committed !== true || data.resource?.type !== "USER") return null;
  const { id, revision } = data.resource;
  return Number.isSafeInteger(id) && id > 0 && Number.isSafeInteger(revision) && revision >= 0 ? { id, revision } : null;
}

export type UserChildCommittedReceipt =
  | { type: "USER_KEY"; userId: number; id: number; revision: number }
  | { type: "USER_WALLET" | "USER_PLAN"; userId: number; id?: number; revision: number };

export function committedUserChildReceipt(error: unknown): UserChildCommittedReceipt | null {
  const response = (error as { response?: { status?: number; data?: Record<string, unknown> } } | null)?.response;
  if (response?.status !== 503) return null;
  const data = response.data;
  const expected = data?.code === 1548 ? ["USER_WALLET_COMMITTED_RESULT_UNAVAILABLE", "USER_WALLET"]
    : data?.code === 1549 ? ["USER_PLAN_COMMITTED_RESULT_UNAVAILABLE", "USER_PLAN"]
    : data?.code === 1550 ? ["USER_KEY_COMMITTED_RESULT_UNAVAILABLE", "USER_KEY"] : null;
  if (!expected || data?.symbol !== expected[0] || data.committed !== true) return null;
  const resource = data.resource as { type?: unknown; user_id?: unknown; id?: unknown; revision?: unknown } | undefined;
  if (resource?.type !== expected[1] || !Number.isSafeInteger(resource.user_id) || (resource.user_id as number) <= 0
    || resource.id !== undefined && (!Number.isSafeInteger(resource.id) || (resource.id as number) <= 0)
    || !Number.isSafeInteger(resource.revision) || (resource.revision as number) < 0) return null;
  const receipt = { userId: resource.user_id as number, revision: resource.revision as number };
  if (resource.type === "USER_KEY") return resource.id === undefined ? null : { type: "USER_KEY", ...receipt, id: resource.id as number };
  return { type: resource.type as "USER_WALLET" | "USER_PLAN", ...receipt, ...(resource.id === undefined ? {} : { id: resource.id as number }) };
}
