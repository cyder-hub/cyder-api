import type {
  LogoutAllResult,
  UserAuthAccess,
  UserPasswordLoginResult,
  ManagerReauthStatus,
  UserTotpLifecycleResult,
  UserTotpRecoveryResult,
  UserTotpRecoverySetup,
  UserTotpState,
  UserTotpStatus,
} from "./types";
import { authErrorCode } from "./authErrors.ts";
import { acceptAccountSubject, assertAccountGeneration, clearAccountSubject, currentAccountGeneration, currentAccountSubject, type AccountSubject } from "./accountScope.ts";

export interface AuthSessionStore {
  lifecycle: "unknown" | "restoring" | "authenticated" | "anonymous";
  subject: AccountSubject | null;
  totpState: UserTotpState | null;
  reauth: ManagerReauthStatus | null;
  setRestoring: () => void;
  setUnknown: () => void;
  setAuthenticated: (token: string, subject: AccountSubject) => void;
  setTotpState: (value: UserTotpState) => void;
  clearReauth: () => void;
  setAnonymous: () => void;
}

export interface AuthSessionDependencies {
  getAuthStore: () => AuthSessionStore;
  getAccessToken: () => string | null;
  setAccessToken: (token: string) => void;
  clearAccessToken: () => void;
  clearLegacyAuthStorage: () => void;
  requestAccess: () => Promise<UserAuthAccess>;
  getTotpStatusRequest: () => Promise<UserTotpStatus>;
  loginWithPassword: (username: string, password: string) => Promise<UserPasswordLoginResult>;
  loginWithTotp: (
    loginChallenge: string,
    totpCode: string,
  ) => Promise<UserAuthAccess>;
  startTotpRecovery: (
    username: string,
    password: string,
    recoveryCode: string,
  ) => Promise<UserTotpRecoverySetup>;
  confirmTotpRecovery: (
    recoveryChallenge: string,
    totpCode: string,
  ) => Promise<UserTotpRecoveryResult>;
  confirmTotpEnrollmentRequest: (
    setupChallenge: string,
    totpCode: string,
  ) => Promise<UserTotpLifecycleResult>;
  confirmTotpReplacementRequest: (
    setupChallenge: string,
    totpCode: string,
  ) => Promise<UserTotpLifecycleResult>;
  disableTotpRequest: (currentTotpCode: string) => Promise<UserTotpLifecycleResult>;
  bootstrapWithPassword: (password: string) => Promise<UserAuthAccess>;
  rotateUserPassword: (
    currentPassword: string,
    newPassword: string,
    totpCode?: string,
  ) => Promise<UserAuthAccess>;
  logoutRequest: (token: string) => Promise<void>;
  logoutAllRequest: (
    currentPassword: string,
    totpCode?: string,
  ) => Promise<LogoutAllResult>;
  announceSessionChanged: () => void;
  announceSessionRevoked: () => void;
  onSessionRevoked: () => void;
  onSubjectInstalled?: (subject: AccountSubject, changed: boolean) => void;
  onPerformanceSettings?: (settings: import("./performanceState.ts").ClientPerformanceSettings) => void;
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
  let pendingRecovery: UserTotpRecoveryResult | null = null;
  let logoutInProgress = false;
  deps.clearLegacyAuthStorage();

  const installAccess = (access: UserAuthAccess): string => {
    const previous = currentAccountSubject();
    const changed = previous?.user_id !== access.subject.user_id ||
      previous.role !== access.subject.role || previous.is_enabled !== access.subject.is_enabled;
    acceptAccountSubject(access.subject);
    deps.setAccessToken(access.access_token);
    deps.getAuthStore().setAuthenticated(access.access_token, access.subject);
    if (access.performance_log) deps.onPerformanceSettings?.(access.performance_log);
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

  const replaceAccess = (access: UserAuthAccess): string => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    deps.getAuthStore().clearReauth();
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

  const getTotpStatus = async (): Promise<UserTotpStatus> => {
    const generation = currentAccountGeneration();
    const started = lifecycleGeneration;
    const status = await deps.getTotpStatusRequest();
    assertAccountGeneration(generation);
    // Routine Access refresh preserves this lifecycle; credential mutations
    // replace it and may already have installed newer binding knowledge.
    if (started === lifecycleGeneration) {
      deps.getAuthStore().setTotpState(status.enabled ? "enabled" : "disabled");
    }
    return status;
  };

  const login = async (
    username: string,
    password: string,
  ): Promise<UserPasswordLoginResult> => {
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
    username: string,
    password: string,
    recoveryCode: string,
  ): Promise<UserTotpRecoverySetup> => {
    pendingRecovery = null;
    invalidateAccessRecovery();
    const started = lifecycleGeneration;
    const setup = await deps.startTotpRecovery(username, password, recoveryCode);
    ensureCurrent(started);
    clearSession();
    deps.announceSessionRevoked();
    return setup;
  };

  const confirmRecovery = async (
    recoveryChallenge: string,
    totpCode: string,
  ): Promise<UserTotpRecoveryResult> => {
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

  const discardPendingRecovery = (): void => { pendingRecovery = null; invalidateAccessRecovery(); };

  const installTotpLifecycle = (
    result: UserTotpLifecycleResult,
    state: UserTotpState,
  ): UserTotpLifecycleResult => {
    replaceAccess(result);
    deps.getAuthStore().setTotpState(state);
    deps.announceSessionChanged();
    return result;
  };

  const confirmTotpEnrollment = async (
    setupChallenge: string,
    totpCode: string,
  ): Promise<UserTotpLifecycleResult> => {
    const started = lifecycleGeneration;
    const result = await deps.confirmTotpEnrollmentRequest(setupChallenge, totpCode);
    ensureCurrent(started);
    return installTotpLifecycle(result, "enabled");
  };

  const confirmTotpReplacement = async (
    setupChallenge: string,
    totpCode: string,
  ): Promise<UserTotpLifecycleResult> => {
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
    const result = await deps.rotateUserPassword(currentPassword, newPassword, totpCode);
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
    getTotpStatus,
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
    discardPendingRecovery,
    confirmTotpEnrollment,
    confirmTotpReplacement,
    disableTotp,
    bootstrap,
    rotatePassword,
    logout,
    logoutAll,
  };
}
