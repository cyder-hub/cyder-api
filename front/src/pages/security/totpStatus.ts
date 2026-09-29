import type { ManagerTotpState, ManagerTotpStatus } from "@/services/types";

export function effectiveManagerTotpState(
  storeState: ManagerTotpState | null,
  status: ManagerTotpStatus | null,
): ManagerTotpState {
  return storeState ?? (status ? (status.enabled ? "enabled" : "disabled") : "unavailable");
}

export function reconcileManagerTotpStatus(
  storeState: ManagerTotpState | null,
  status: ManagerTotpStatus | null,
): ManagerTotpStatus | null {
  if (!storeState || storeState === "unavailable" || status?.enabled === (storeState === "enabled")) return status;
  return { enabled: storeState === "enabled" };
}
