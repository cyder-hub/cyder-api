import type { AuthLifecycle, BootstrapLoadState } from "@/store/authStore";
import type { AccountSubject } from "@/services/accountScope";

export type AuthRouteKind = "bootstrap" | "login" | "protected" | "public";
export type AuthRouteDecision = "allow" | "bootstrap" | "login" | "account" | "restore";

export interface AuthRouteDecisionInput {
  bootstrapState: BootstrapLoadState;
  routeKind: AuthRouteKind;
  lifecycle: AuthLifecycle;
}

export function decideAuthRoute(input: AuthRouteDecisionInput): AuthRouteDecision {
  if (input.bootstrapState === "error") {
    return input.routeKind === "bootstrap" ? "allow" : "bootstrap";
  }
  if (input.bootstrapState === "uninitialized") {
    return input.routeKind === "bootstrap" ? "allow" : "bootstrap";
  }
  if (input.bootstrapState !== "ready") {
    return "bootstrap";
  }

  if (input.routeKind === "bootstrap") {
    if (input.lifecycle === "authenticated") return "account";
    return input.lifecycle === "anonymous" ? "login" : "restore";
  }
  if (input.routeKind === "protected") {
    if (input.lifecycle === "authenticated") return "allow";
    return input.lifecycle === "anonymous" ? "login" : "restore";
  }
  if (input.routeKind === "login") {
    if (input.lifecycle === "authenticated") return "account";
    return input.lifecycle === "anonymous" ? "allow" : "restore";
  }
  return "allow";
}

export function mayEnterAdminRoute(
  subject: AccountSubject | null,
  requiresAdmin: boolean,
): boolean {
  return !requiresAdmin || (subject?.role === "admin" && subject.is_enabled);
}
