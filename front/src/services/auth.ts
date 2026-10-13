import { useAuthStore } from "@/store/authStore";
import type { AxiosRequestConfig } from "axios";
import { request } from "./http";
import type {
  LogoutAllResult,
  UserAuthAccess,
  ManagerBootstrapStatus,
  UserPasswordLoginResult,
  ManagerReauthRequest,
  ManagerReauthStatus,
  UserTotpLifecycleResult,
  UserTotpRecoveryResult,
  UserTotpRecoverySetup,
  UserTotpSetup,
  UserTotpStatus,
} from "./types";
import { createAuthSessionActions } from "./authSession";
import { configurePerformanceClient } from "./performance.ts";
import { createAuthCoordination } from "./authCoordination";
import { navigateForSubject, navigateToManagerLogin, registerAuthRecovery } from "./authRuntime";
import {
  clearAccessToken,
  clearLegacyAuthStorage,
  getAccessToken,
  setAccessToken,
} from "./authTokens";
import { assertAccountGeneration, currentAccountGeneration } from "./accountScope";

let coordination: ReturnType<typeof createAuthCoordination> | null = null;

export function requestAccess(): Promise<UserAuthAccess> {
  return request.post("/api/auth/access", {}, noAuthRetry);
}

export function reauthenticateUser(
  payload: ManagerReauthRequest,
): Promise<ManagerReauthStatus> {
  return request.post<{ approval_ticket: string; expires_in: number }, { approval_ticket: string; expires_in: number }>(
    "/api/auth/reauth", payload, noAuthRetry,
  ).then((result) => ({
    ...result,
    scope: payload.scope,
    method: payload.method,
    verified_until: Math.floor(Date.now() / 1000) + result.expires_in,
  }));
}

function withUserApproval<T>(payload: ManagerReauthRequest, action: (ticket: string) => Promise<T>): Promise<T> {
  const generation = currentAccountGeneration();
  return reauthenticateUser(payload).then(({ approval_ticket }) => {
    assertAccountGeneration(generation);
    return action(approval_ticket);
  });
}

export function loginWithPassword(
  username: string,
  password: string,
): Promise<UserPasswordLoginResult> {
  return request.post("/api/auth/login/password", { username, password }, noAuthRetry);
}

export function loginWithTotp(
  loginChallenge: string,
  totpCode: string,
): Promise<UserAuthAccess> {
  return request.post(
    "/api/auth/login/totp",
    {
      login_challenge: loginChallenge,
      totp_code: totpCode,
    },
    noAuthRetry,
  );
}

export function startTotpRecovery(
  username: string,
  password: string,
  recoveryCode: string,
): Promise<UserTotpRecoverySetup> {
  return request.post(
    "/api/auth/recovery/start",
    {
      username,
      password,
      recovery_code: recoveryCode,
    },
    noAuthRetry,
  );
}

export function confirmTotpRecovery(
  setupChallenge: string,
  totpCode: string,
): Promise<UserTotpRecoveryResult> {
  return request.post(
    "/api/auth/recovery/confirm",
    {
      setup_challenge: setupChallenge,
      totp_code: totpCode,
    },
    noAuthRetry,
  );
}

export function startTotpEnrollment(
  currentPassword: string,
): Promise<UserTotpSetup> {
  return withUserApproval({ scope: "totp_manage", method: "password", password: currentPassword },
    (approval_ticket) => request.post("/api/auth/totp/enroll/start", { approval_ticket }, noAuthRetry));
}

export function confirmTotpEnrollmentRequest(
  setupChallenge: string,
  totpCode: string,
): Promise<UserTotpLifecycleResult> {
  return request.post(
    "/api/auth/totp/enroll/confirm",
    {
      setup_challenge: setupChallenge,
      totp_code: totpCode,
    },
    noAuthRetry,
  );
}

export function startTotpReplacement(
  currentTotpCode: string,
): Promise<UserTotpSetup> {
  return withUserApproval({ scope: "totp_manage", method: "totp", totp_code: currentTotpCode },
    (approval_ticket) => request.post("/api/auth/totp/replace/start", { approval_ticket }, noAuthRetry));
}

export function confirmTotpReplacementRequest(
  setupChallenge: string,
  totpCode: string,
): Promise<UserTotpLifecycleResult> {
  return request.post(
    "/api/auth/totp/replace/confirm",
    {
      setup_challenge: setupChallenge,
      totp_code: totpCode,
    },
    noAuthRetry,
  );
}

export function disableTotpRequest(
  currentTotpCode: string,
): Promise<UserTotpLifecycleResult> {
  return withUserApproval({ scope: "totp_manage", method: "totp", totp_code: currentTotpCode },
    (approval_ticket) => request.post("/api/auth/totp/disable", { approval_ticket }, noAuthRetry));
}

export function getBootstrapStatus(): Promise<ManagerBootstrapStatus> {
  return request.get("/api/auth/bootstrap/status");
}

export function bootstrapWithPassword(
  password: string,
): Promise<UserAuthAccess> {
  return request.post("/api/auth/bootstrap", { password }, noAuthRetry);
}

export function rotateUserPassword(
  currentPassword: string,
  newPassword: string,
  totpCode?: string,
): Promise<UserAuthAccess> {
  const credential: ManagerReauthRequest = totpCode
    ? { scope: "change_password", method: "totp", totp_code: totpCode }
    : { scope: "change_password", method: "password", password: currentPassword };
  return withUserApproval(credential, (approval_ticket) => request.post(
    "/api/me/password",
    { current_password: currentPassword, new_password: newPassword, approval_ticket },
    noAuthRetry,
  ));
}

export function logoutRequest(token: string): Promise<void> {
  return request.post("/api/auth/logout", {}, {
    ...noAuthRetry,
    headers: { Authorization: `Bearer ${token}` },
  });
}

export function logoutAllRequest(
  currentPassword: string,
  totpCode?: string,
): Promise<LogoutAllResult> {
  const credential: ManagerReauthRequest = totpCode
    ? { scope: "logout_all", method: "totp", totp_code: totpCode }
    : { scope: "logout_all", method: "password", password: currentPassword };
  return withUserApproval(credential, (approval_ticket) => request.post(
    "/api/auth/logout_all", { approval_ticket }, noAuthRetry,
  ));
}

const authSession = createAuthSessionActions({
  getAuthStore: useAuthStore,
  getAccessToken,
  setAccessToken,
  clearAccessToken,
  clearLegacyAuthStorage,
  requestAccess,
  getTotpStatusRequest: () => request.get<UserTotpStatus, UserTotpStatus>("/api/auth/totp/status"),
  loginWithPassword,
  loginWithTotp,
  startTotpRecovery,
  confirmTotpRecovery,
  confirmTotpEnrollmentRequest,
  confirmTotpReplacementRequest,
  disableTotpRequest,
  bootstrapWithPassword,
  rotateUserPassword,
  logoutRequest,
  logoutAllRequest,
  announceSessionChanged: () => coordination?.announceSessionChanged(),
  announceSessionRevoked: () => coordination?.announceSessionRevoked(),
  onSessionRevoked: navigateToManagerLogin,
  onPerformanceSettings: configurePerformanceClient,
  onSubjectInstalled: (subject, changed) => {
    if (changed) navigateForSubject(subject);
  },
});

export const {
  getTotpStatus,
  restoreSession,
  recoverAccess,
  invalidateAccessRecovery,
  revokeLocalSession,
  clearForPeerSessionChange,
  revokeAndAnnounce,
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
} = authSession;

const noAuthRetry = {
  _skipAuthRetry: true,
} as AxiosRequestConfig;

registerAuthRecovery(restoreSession, recoverAccess, revokeAndAnnounce);

export function startAuthCoordination(): void {
  coordination ??= createAuthCoordination({
    recoverAccess,
    invalidateAccessRecovery,
    revokeLocalSession,
    clearForPeerSessionChange,
  });
}

export function announceAuthorizationChanged(): void {
  coordination?.announceAuthorizationChanged();
}

export function recheckAuthVerification(): void {
  coordination?.recheck();
}
