/** A browser profile has one current login subject. This module never stores credentials. */
export interface AccountSubject {
  user_id: number;
  username: string;
  nickname: string;
  role: "admin" | "manager" | "user";
  is_enabled: boolean;
}

export class AccountScopeSupersededError extends Error {
  constructor() {
    super("the account changed while the request was in flight");
    this.name = "AccountScopeSupersededError";
  }
}

type ScopeListener = (generation: number) => void;
export interface AccountVerificationState { pending: boolean; failed: boolean }
type VerificationListener = (state: AccountVerificationState) => void;

let subject: AccountSubject | null = null;
let generation = 0;
let controller = new AbortController();
const listeners = new Set<ScopeListener>();
const verificationListeners = new Set<VerificationListener>();
const verificationWaiters = new Set<() => void>();
let verificationPending = false;
let verificationFailed = false;

export function currentAccountSubject(): AccountSubject | null {
  return subject;
}

export function currentAccountGeneration(): number {
  return generation;
}

export function accountScopeSignal(): AbortSignal {
  return controller.signal;
}

export function assertAccountGeneration(expected: number): void {
  if (generation !== expected) throw new AccountScopeSupersededError();
}

function advanceScope(): void {
  const previous = controller;
  controller = new AbortController();
  generation += 1;
  previous.abort();
  for (const listener of listeners) listener(generation);
}

function notifyVerification(): void {
  const state = accountVerificationState();
  for (const listener of verificationListeners) listener(state);
}

export function accountVerificationState(): AccountVerificationState {
  return { pending: verificationPending, failed: verificationFailed };
}

export function onAccountVerificationChange(listener: VerificationListener): () => void {
  verificationListeners.add(listener);
  return () => verificationListeners.delete(listener);
}

/** Hide the previous account while a focus check resolves; a real switch aborts its reads. */
export function beginAccountVerification(): void {
  if (subject === null) return;
  if (verificationPending) {
    if (verificationFailed) {
      verificationFailed = false;
      notifyVerification();
    }
    return;
  }
  verificationPending = true;
  verificationFailed = false;
  notifyVerification();
}

export function failAccountVerification(): void {
  if (!verificationPending) return;
  verificationFailed = true;
  notifyVerification();
}

function finishAccountVerification(): void {
  if (!verificationPending) return;
  verificationPending = false;
  verificationFailed = false;
  for (const resolve of verificationWaiters) resolve();
  verificationWaiters.clear();
  notifyVerification();
}

/** Protected requests wait while the visible tab cannot prove its current subject. */
export function waitForAccountVerification(signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.reject(new AccountScopeSupersededError());
  if (!verificationPending) return Promise.resolve();
  return new Promise<void>((resolve, reject) => {
    const complete = () => {
      signal?.removeEventListener("abort", abort);
      resolve();
    };
    const abort = () => {
      verificationWaiters.delete(complete);
      reject(new AccountScopeSupersededError());
    };
    verificationWaiters.add(complete);
    signal?.addEventListener("abort", abort, { once: true });
  });
}

/** A refreshed Access for the same User leaves caches and in-flight reads intact. */
export function acceptAccountSubject(next: AccountSubject): number {
  if (
    subject?.user_id !== next.user_id ||
    subject.role !== next.role ||
    subject.is_enabled !== next.is_enabled
  ) {
    advanceScope();
  }
  subject = { ...next };
  finishAccountVerification();
  return generation;
}

/** Call on logout, revocation, or an announced tab switch before recovering. */
export function clearAccountSubject(): number {
  if (subject !== null) advanceScope();
  subject = null;
  finishAccountVerification();
  return generation;
}

/** Revoke cached permissions and pending reads without changing the login subject. */
export function invalidateAccountData(): number {
  if (subject !== null) advanceScope();
  return generation;
}

export function onAccountScopeChange(listener: ScopeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Preserve caller cancellation while also aborting on an account switch. */
export function accountRequestSignal(caller?: AbortSignal): AbortSignal {
  const scope = accountScopeSignal();
  if (!caller || caller === scope) return scope;
  if (typeof AbortSignal.any === "function") return AbortSignal.any([caller, scope]);
  const combined = new AbortController();
  const abort = () => combined.abort();
  if (caller.aborted || scope.aborted) abort();
  else {
    caller.addEventListener("abort", abort, { once: true });
    scope.addEventListener("abort", abort, { once: true });
    combined.signal.addEventListener("abort", () => {
      caller.removeEventListener("abort", abort);
      scope.removeEventListener("abort", abort);
    }, { once: true });
  }
  return combined.signal;
}
