import type { AccountSubject } from "../services/accountScope.ts";
import { RouteName } from "./route-names.ts";

// These are the fixed cyder-domain UserOperation contracts, never configurable roles.
export type UserOperation =
  | "SELF_ACCOUNT" | "SELF_KEYS" | "SELF_PASSWORD" | "SELF_TOTP"
  | "PROVIDER_MANAGEMENT" | "MODEL_MANAGEMENT" | "REQUEST_PATCH_MANAGEMENT"
  | "PRICING_MANAGEMENT" | "GROUP_MANAGEMENT" | "OPERATIONS_READ" | "OPERATIONS_EVENT_MANAGE"
  | "DIAGNOSTICS_EXECUTE" | "DIAGNOSTICS_SETTINGS_READ" | "SECRET_REVEAL" | "OPERATION_AUDIT_READ"
  | "USER_MANAGEMENT" | "USER_ROLE_CHANGE" | "USER_TOTP_CLEAR"
  | "WALLET_MANAGEMENT" | "KEY_POLICY_MANAGEMENT" | "DIAGNOSTICS_SETTINGS_WRITE"
  | "SYSTEM_GOVERNANCE" | "UNCLASSIFIED";

const selfOperations = new Set<UserOperation>(["SELF_ACCOUNT", "SELF_KEYS", "SELF_PASSWORD", "SELF_TOTP"]);
const managementOperations = new Set<UserOperation>([
  "PROVIDER_MANAGEMENT", "MODEL_MANAGEMENT", "REQUEST_PATCH_MANAGEMENT", "PRICING_MANAGEMENT",
  "GROUP_MANAGEMENT", "OPERATIONS_READ", "OPERATIONS_EVENT_MANAGE", "DIAGNOSTICS_EXECUTE", "DIAGNOSTICS_SETTINGS_READ", "SECRET_REVEAL", "OPERATION_AUDIT_READ",
]);
const adminOperations = new Set<UserOperation>([
  "USER_MANAGEMENT", "USER_ROLE_CHANGE", "USER_TOTP_CLEAR", "WALLET_MANAGEMENT",
  "KEY_POLICY_MANAGEMENT", "DIAGNOSTICS_SETTINGS_WRITE", "SYSTEM_GOVERNANCE",
]);

export function mayPerformUserOperation(subject: AccountSubject | null, operation: UserOperation): boolean {
  if (!subject?.is_enabled || !["admin", "manager", "user"].includes(subject.role)) return false;
  if (selfOperations.has(operation)) return true;
  if (managementOperations.has(operation)) return subject.role === "admin" || subject.role === "manager";
  return adminOperations.has(operation) && subject.role === "admin";
}

export const managementPageOperations: Readonly<Partial<Record<RouteName, UserOperation>>> = {
  [RouteName.Dashboard]: "OPERATIONS_READ",
  [RouteName.UsageStatistics]: "OPERATIONS_READ",
  [RouteName.Record]: "OPERATIONS_READ",
  [RouteName.OperationAudit]: "OPERATION_AUDIT_READ",
  [RouteName.OperationsEvents]: "OPERATIONS_READ",
  [RouteName.OperationsEventDetail]: "OPERATIONS_READ",
  [RouteName.ProviderRuntime]: "OPERATIONS_READ",
  [RouteName.Cost]: "OPERATIONS_READ",
  [RouteName.Provider]: "PROVIDER_MANAGEMENT",
  [RouteName.ProviderNew]: "PROVIDER_MANAGEMENT",
  [RouteName.ProviderEdit]: "PROVIDER_MANAGEMENT",
  [RouteName.Model]: "MODEL_MANAGEMENT",
  [RouteName.ModelEdit]: "MODEL_MANAGEMENT",
  [RouteName.LogicalModel]: "MODEL_MANAGEMENT",
  [RouteName.UserGroups]: "GROUP_MANAGEMENT",
  [RouteName.RateCard]: "PRICING_MANAGEMENT",
  [RouteName.RateCardNew]: "PRICING_MANAGEMENT",
  [RouteName.RateCardEdit]: "PRICING_MANAGEMENT",
  [RouteName.PricingAdjustment]: "PRICING_MANAGEMENT",
  [RouteName.PricingSchedule]: "PRICING_MANAGEMENT",
  [RouteName.PricingScheduleNew]: "PRICING_MANAGEMENT",
  [RouteName.PricingScheduleEdit]: "PRICING_MANAGEMENT",
  [RouteName.LegacyScheduleCheck]: "PRICING_MANAGEMENT",
  [RouteName.FxRate]: "PRICING_MANAGEMENT",
  [RouteName.Settings]: "OPERATIONS_READ",
  [RouteName.OperationsSettings]: "SYSTEM_GOVERNANCE",
  [RouteName.User]: "USER_MANAGEMENT",
  [RouteName.UserDetail]: "USER_MANAGEMENT",
  [RouteName.PortableConfig]: "SYSTEM_GOVERNANCE",
  [RouteName.Security]: "SYSTEM_GOVERNANCE",
};

export function mayEnterManagementRoute(
  subject: AccountSubject | null,
  requiresManagement: boolean,
  routeName: unknown,
): boolean {
  if (!requiresManagement) return true;
  const operation = typeof routeName === "string"
    ? managementPageOperations[routeName as RouteName] : undefined;
  return operation !== undefined && mayPerformUserOperation(subject, operation);
}

export function permittedManagementItems<T extends { name: RouteName }>(items: readonly T[], subject: AccountSubject | null): T[] {
  return items.filter((item) => mayEnterManagementRoute(subject, true, item.name));
}
