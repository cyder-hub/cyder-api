import { useAuthStore } from "../store/authStore.ts";
import type { ManagerReauthStatus } from "./types/auth";
import type { AxiosRequestConfig } from "axios";
import { assertAccountGeneration, currentAccountGeneration } from "./accountScope.ts";

type ManagerReauthScope = ManagerReauthStatus["scope"];
type ManagerReauthPresenter = (scope: ManagerReauthScope) => Promise<boolean>;

let presenter: ManagerReauthPresenter | null = null;
let pendingPrompt: Promise<boolean> | null = null;

export class ManagerReauthCancelledError extends Error {
  constructor() {
    super("manager reauthentication was cancelled");
    this.name = "ManagerReauthCancelledError";
  }
}

export class ManagerReauthUnavailableError extends Error {
  constructor() {
    super("manager reauthentication is unavailable");
    this.name = "ManagerReauthUnavailableError";
  }
}

export function isManagerReauthCancelled(
  error: unknown,
): error is ManagerReauthCancelledError {
  return error instanceof ManagerReauthCancelledError;
}

export function approvalRequestConfig(ticket: string): AxiosRequestConfig & { _skipAuthRetry: true } {
  return {
    _skipAuthRetry: true,
    headers: { "X-Cyder-Approval": ticket },
  };
}

export function hasValidManagerReauth(
  reauth: ManagerReauthStatus | null,
  scope: ManagerReauthScope,
  nowMs = Date.now(),
): boolean {
  return (
    reauth?.scope === scope &&
    reauth.approval_ticket.length > 0 &&
    reauth.verified_until * 1000 > nowMs
  );
}

export function hasValidSecretGovernanceReauth(reauth: ManagerReauthStatus | null, nowMs = Date.now()): boolean {
  return hasValidManagerReauth(reauth, "secret_governance", nowMs);
}

export function registerManagerReauthPresenter(
  nextPresenter: ManagerReauthPresenter,
): () => void {
  presenter = nextPresenter;
  return () => {
    if (presenter === nextPresenter) presenter = null;
  };
}

export async function ensureManagerReauth(scope: ManagerReauthScope): Promise<string> {
  const generation = currentAccountGeneration();
  const store = useAuthStore();
  while (!hasValidManagerReauth(store.reauth, scope)) {
    if (!presenter) throw new ManagerReauthUnavailableError();
    if (pendingPrompt) {
      await pendingPrompt;
      assertAccountGeneration(generation);
      continue;
    }
    const prompt = presenter(scope).finally(() => { pendingPrompt = null; });
    pendingPrompt = prompt;
    const accepted = await prompt;
    assertAccountGeneration(generation);
    if (!accepted) throw new ManagerReauthCancelledError();
  }
  if (!hasValidManagerReauth(store.reauth, scope)) {
    throw new ManagerReauthUnavailableError();
  }
  assertAccountGeneration(generation);
  const ticket = store.reauth!.approval_ticket;
  store.clearReauth();
  return ticket;
}

export const ensureSecretGovernanceReauth = (): Promise<string> => ensureManagerReauth("secret_governance");

export async function runWithManagerReauth<T>(
  scope: ManagerReauthScope,
  action: (approvalTicket: string) => Promise<T>,
): Promise<T> {
  const generation = currentAccountGeneration();
  const ticket = await ensureManagerReauth(scope);
  assertAccountGeneration(generation);
  return action(ticket);
}

export async function runWithSecretGovernanceReauth<T>(
  action: (approvalTicket: string) => Promise<T>,
): Promise<T> {
  return runWithManagerReauth("secret_governance", action);
}
