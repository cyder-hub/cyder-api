import type { UserTotpState, UserTotpStatus } from "@/services/types";

export function effectiveUserTotpState(
  storeState: UserTotpState | null,
  status: UserTotpStatus | null,
): UserTotpState {
  return storeState ?? (status ? (status.enabled ? "enabled" : "disabled") : "unavailable");
}

export function reconcileUserTotpStatus(
  storeState: UserTotpState | null,
  status: UserTotpStatus | null,
): UserTotpStatus | null {
  if (!storeState || storeState === "unavailable" || status?.enabled === (storeState === "enabled")) return status;
  return { enabled: storeState === "enabled" };
}
