import type {
  LogoutAllResult,
  ManagerAuthAccess,
  ManagerPasswordLoginResult,
  ManagerReauthStatus,
  ManagerTotpLifecycleResult,
  ManagerTotpRecoveryResult,
  ManagerTotpRecoverySetup,
  ManagerTotpState,
} from "./types";
import { authErrorCode } from "./authErrors.ts";
import { acceptAccountSubject, clearAccountSubject, currentAccountSubject, type AccountSubject } from "./accountScope.ts";

export interface AuthSessionStore {
  lifecycle: "unknown" | "restoring" | "authenticated" | "anonymous";
  subject: AccountSubject | null;
  totpState: ManagerTotpState | null;
  reauth: ManagerReauthStatus | null;
  setRestoring: () => void;
  setUnknown: () => void;
  setAuthenticated: (token: string, subject: AccountSubject) => void;
  setTotpState: (value: ManagerTotpState) => void;
  setAnonymous: () => void;
}

export interface AuthSessionDependencies {
  getAuthStore: () => AuthSessionStore;
  getAccessToken: () => string | null;
  setAccessToken: (token: string) => void;
  clearAccessToken: () => void;
  clearLegacyAuthStorage: () => void;
  requestAccess: () => Promise<ManagerAuthAccess>;
  loginWithPassword: (username: string, password: string) => Promise<ManagerPasswordLoginResult>;
  loginWithTotp: (
    loginChallenge: string,
    totpCode: string,
  ) => Promise<ManagerAuthAccess>;
  startTotpRecovery: (
    password: string,
    recoveryCode: string,
  ) => Promise<ManagerTotpRecoverySetup>;
  confirmTotpRecovery: (
    recoveryChallenge: string,
    totpCode: string,
  ) => Promise<ManagerTotpRecoveryResult>;
  confirmTotpEnrollmentRequest: (
    setupChallenge: string,
    totpCode: string,
  ) => Promise<ManagerTotpLifecycleResult>;
  confirmTotpReplacementRequest: (
    setupChallenge: string,
    totpCode: string,
  ) => Promise<ManagerTotpLifecycleResult>;
  disableTotpRequest: (currentTotpCode: string) => Promise<ManagerTotpLifecycleResult>;
  bootstrapWithPassword: (password: string) => Promise<ManagerAuthAccess>;
  rotateManagerPassword: (
    currentPassword: string,
    newPassword: string,
    totpCode?: string,
  ) => Promise<ManagerAuthAccess>;
  logoutRequest: (token: string) => Promise<void>;
  logoutAllRequest: (
    currentPassword: string,
    totpCode?: string,
  ) => Promise<LogoutAllResult>;
  announceSessionChanged: () => void;
  announceSessionRevoked: () => void;
  onSessionRevoked: () => void;
  onSubjectInstalled?: (subject: AccountSubject, changed: boolean) => void;
}

export interface LogoutOutcome {
  serverRevocationConfirmed: boolean;
}

class AuthLifecycleSupersededError extends Error {
  constructor() {
    super("authentication lifecycle changed while a request was in flight");
    this.name = "AuthLifecycleSupersededError";
  }
}

function isDefinitiveSessionFailure(error: unknown): boolean {
  return [1401, 1402, 1410].includes(authErrorCode(error) ?? -1);
}

export function createAuthSessionActions(deps: AuthSessionDependencies) {
  let accessPromise: Promise<string> | null = null;
  let lifecycleGeneration = 0;
  let pendingRecovery: ManagerTotpRecoveryResult | null = null;
  let logoutInProgress = false;
  deps.clearLegacyAuthStorage();

  const installAccess = (access: ManagerAuthAccess): string => {
    const previous = currentAccountSubject();
    const changed = previous?.user_id !== access.subject.user_id ||
      previous.role !== access.subject.role || previous.is_enabled !== access.subject.is_enabled;
    acceptAccountSubject(access.subject);
    deps.setAccessToken(access.access_token);
    deps.getAuthStore().setAuthenticated(access.access_token, access.subject);
    deps.onSubjectInstalled?.(access.subject, changed);
    return access.access_token;
  };

  const invalidateAccessRecovery = (): void => {
    lifecycleGeneration += 1;
    accessPromise = null;
  };

  const ensureCurrent = (started: number): void => {
    if (started !== lifecycleGeneration) throw new AuthLifecycleSupersededError();
  };

  const replaceAccess = (access: ManagerAuthAccess): string => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    return installAccess(access);
  };

  const clearSession = (): void => {
    clearAccountSubject();
    deps.clearAccessToken();
    deps.getAuthStore().setAnonymous();
  };

  const revokeLocalSession = (announce = false): void => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    clearSession();
    if (announce) deps.announceSessionRevoked();
    deps.onSessionRevoked();
  };

  const clearForPeerSessionChange = (): void => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    clearSession();
  };

  const recoverAccess = async (): Promise<string> => {
    if (pendingRecovery || logoutInProgress) {
      throw new AuthLifecycleSupersededError();
    }
    if (accessPromise) return accessPromise;

    const store = deps.getAuthStore();
    const previousLifecycle = store.lifecycle;
    const previousAccess = deps.getAccessToken();
    const previousSubject = store.subject;
    if (previousLifecycle !== "authenticated") {
      store.setRestoring();
    }

    const recoveryGeneration = lifecycleGeneration;
    const currentPromise = deps
      .requestAccess()
      .then((access) => {
        if (recoveryGeneration !== lifecycleGeneration) {
          throw new AuthLifecycleSupersededError();
        }
        return installAccess(access);
      })
      .catch((error: unknown) => {
        if (recoveryGeneration !== lifecycleGeneration) {
          throw error;
        }
        if (isDefinitiveSessionFailure(error)) {
          revokeLocalSession(true);
        } else if (
          previousLifecycle === "authenticated" &&
          previousAccess !== null
        ) {
          if (previousSubject) {
            store.setAuthenticated(previousAccess, previousSubject);
          } else {
            store.setUnknown();
          }
        } else {
          store.setUnknown();
        }
        throw error;
      })
      .finally(() => {
        if (accessPromise === currentPromise) {
          accessPromise = null;
        }
      });
    accessPromise = currentPromise;
    return currentPromise;
  };

  const restoreSession = async (): Promise<boolean> => {
    const store = deps.getAuthStore();
    if (
      store.lifecycle === "authenticated" &&
      deps.getAccessToken() !== null
    ) {
      return true;
    }
    try {
      await recoverAccess();
      return true;
    } catch {
      return false;
    }
  };

  const login = async (
    username: string,
    password: string,
  ): Promise<ManagerPasswordLoginResult> => {
    invalidateAccessRecovery();
    const started = lifecycleGeneration;
    const result = await deps.loginWithPassword(username, password);
    ensureCurrent(started);
    if (result.state === "authenticated") {
      replaceAccess(result);
      deps.announceSessionChanged();
    }
    return result;
  };

  const completeTotpLogin = async (
    loginChallenge: string,
    totpCode: string,
  ): Promise<void> => {
    invalidateAccessRecovery();
    const started = lifecycleGeneration;
    const access = await deps.loginWithTotp(loginChallenge, totpCode);
    ensureCurrent(started);
    replaceAccess(access);
    deps.getAuthStore().setTotpState("enabled");
    deps.announceSessionChanged();
  };

  const startRecovery = async (
    password: string,
    recoveryCode: string,
  ): Promise<ManagerTotpRecoverySetup> => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    const started = lifecycleGeneration;
    const setup = await deps.startTotpRecovery(password, recoveryCode);
    ensureCurrent(started);
    clearSession();
    deps.announceSessionRevoked();
    return setup;
  };

  const confirmRecovery = async (
    recoveryChallenge: string,
    totpCode: string,
  ): Promise<ManagerTotpRecoveryResult> => {
    const started = lifecycleGeneration;
    const result = await deps.confirmTotpRecovery(recoveryChallenge, totpCode);
    ensureCurrent(started);
    invalidateAccessRecovery();
    pendingRecovery = result;
    return result;
  };

  const finishRecovery = (): void => {
    const result = pendingRecovery;
    if (!result) throw new AuthLifecycleSupersededError();
    replaceAccess(result);
    deps.getAuthStore().setTotpState("enabled");
    deps.announceSessionChanged();
  };

  const pendingRecoveryCodes = (): string[] | null =>
    pendingRecovery ? [...pendingRecovery.recovery_codes] : null;

  const installTotpLifecycle = (
    result: ManagerTotpLifecycleResult,
    state: ManagerTotpState,
  ): ManagerTotpLifecycleResult => {
    replaceAccess(result);
    deps.getAuthStore().setTotpState(state);
    deps.announceSessionChanged();
    return result;
  };

  const confirmTotpEnrollment = async (
    setupChallenge: string,
    totpCode: string,
  ): Promise<ManagerTotpLifecycleResult> => {
    const started = lifecycleGeneration;
    const result = await deps.confirmTotpEnrollmentRequest(setupChallenge, totpCode);
    ensureCurrent(started);
    return installTotpLifecycle(result, "enabled");
  };

  const confirmTotpReplacement = async (
    setupChallenge: string,
    totpCode: string,
  ): Promise<ManagerTotpLifecycleResult> => {
    const started = lifecycleGeneration;
    const result = await deps.confirmTotpReplacementRequest(setupChallenge, totpCode);
    ensureCurrent(started);
    return installTotpLifecycle(result, "enabled");
  };

  const disableTotp = async (
    currentTotpCode: string,
  ): Promise<void> => {
    const started = lifecycleGeneration;
    const result = await deps.disableTotpRequest(currentTotpCode);
    ensureCurrent(started);
    installTotpLifecycle(result, "disabled");
  };

  const bootstrap = async (password: string): Promise<void> => {
    const started = lifecycleGeneration;
    const result = await deps.bootstrapWithPassword(password);
    ensureCurrent(started);
    replaceAccess(result);
    deps.announceSessionChanged();
  };

  const rotatePassword = async (
    currentPassword: string,
    newPassword: string,
    totpCode?: string,
  ): Promise<void> => {
    const started = lifecycleGeneration;
    const result = await deps.rotateManagerPassword(currentPassword, newPassword, totpCode);
    ensureCurrent(started);
    replaceAccess(result);
    deps.announceSessionChanged();
  };

  const logout = async (): Promise<LogoutOutcome> => {
    invalidateAccessRecovery();
    const started = lifecycleGeneration;
    const subject = deps.getAuthStore().subject;
    let token = deps.getAccessToken();
    let serverRevocationConfirmed = false;
    logoutInProgress = true;
    try {
      try {
        const refreshed = await deps.requestAccess();
        if (subject?.user_id === refreshed.subject.user_id) {
          token = refreshed.access_token;
        } else {
          token = null;
        }
      } catch {
        // A valid in-memory Access may still revoke the server session.
      }
      if (started === lifecycleGeneration && token) {
        await deps.logoutRequest(token);
        serverRevocationConfirmed = true;
      }
    } catch {
      serverRevocationConfirmed = false;
    } finally {
      logoutInProgress = false;
      if (started === lifecycleGeneration) revokeLocalSession(true);
    }
    return { serverRevocationConfirmed };
  };

  const logoutAll = async (
    currentPassword: string,
    totpCode?: string,
  ): Promise<LogoutAllResult> => {
    const started = lifecycleGeneration;
    const result = await deps.logoutAllRequest(currentPassword, totpCode);
    ensureCurrent(started);
    revokeLocalSession(true);
    return result;
  };

  return {
    restoreSession,
    recoverAccess,
    invalidateAccessRecovery,
    revokeLocalSession: () => revokeLocalSession(false),
    clearForPeerSessionChange,
    revokeAndAnnounce: () => revokeLocalSession(true),
    login,
    completeTotpLogin,
    startRecovery,
    confirmRecovery,
    finishRecovery,
    pendingRecoveryCodes,
    confirmTotpEnrollment,
    confirmTotpReplacement,
    disableTotp,
    bootstrap,
    rotatePassword,
    logout,
    logoutAll,
  };
}
