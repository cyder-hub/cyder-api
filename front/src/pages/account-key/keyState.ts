import { shallowRef } from "vue";
import type { SelfKey, SelfKeyCreate, SelfKeyIssued, SelfKeyPage } from "@/services/types/selfKeys";

export type KeyCapacity = "AVAILABLE" | "AT_LIMIT" | "OVER_LIMIT";

export function keyCapacity(page: SelfKeyPage): KeyCapacity {
  if (page.total > page.max_keys_per_user) return "OVER_LIMIT";
  if (page.total === page.max_keys_per_user) return "AT_LIMIT";
  return "AVAILABLE";
}

export function canCreateKey(page: SelfKeyPage): boolean {
  return keyCapacity(page) === "AVAILABLE" && page.can_create;
}

export function canRotateKey(page: SelfKeyPage, key: SelfKey): boolean {
  return keyCapacity(page) !== "OVER_LIMIT" && key.can_rotate;
}

export function buildSelfKeyCreate(
  name: string,
  description: string,
  expiryLocal: string,
  nowMs: number,
): SelfKeyCreate | null {
  const normalizedName = name.trim();
  const normalizedDescription = description.trim();
  if (!normalizedName || [...normalizedName].length > 120 || [...normalizedDescription].length > 500) return null;
  const expiry = expiryLocal ? new Date(expiryLocal).getTime() : null;
  if (expiry !== null && (!Number.isSafeInteger(expiry) || expiry <= nowMs)) return null;
  return {
    name: normalizedName,
    description: normalizedDescription || null,
    expires_at: expiry,
  };
}

/** A secret is held only by the live page while its success dialog is open. */
export function createEphemeralKeySecret() {
  const issued = shallowRef<SelfKeyIssued | null>(null);
  let epoch = 0;
  return {
    issued,
    epoch: () => epoch,
    clear: () => { issued.value = null; epoch += 1; },
    accept: (result: SelfKeyIssued, started: number): boolean => {
      if (started !== epoch) return false;
      issued.value = result;
      return true;
    },
  };
}
