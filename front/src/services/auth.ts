import { useAuthStore } from "@/store/authStore";
import type { AxiosRequestConfig } from "axios";
import { request } from "./http";
import type {
  LogoutAllResult,
  ManagerAuthAccess,
  ManagerBootstrapStatus,
  ManagerPasswordLoginResult,
  ManagerReauthRequest,
  ManagerReauthStatus,
  ManagerTotpLifecycleResult,
  ManagerTotpRecoveryResult,
  ManagerTotpRecoverySetup,
  ManagerTotpSetup,
  ManagerTotpStatus,
} from "./types";
import { createAuthSessionActions } from "./authSession";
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

export function requestAccess(): Promise<ManagerAuthAccess> {
  return request.post("/api/auth/access", {}, noAuthRetry);
}

export function reauthenticateManager(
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

export function loginWithPassword(
  username: string,
  password: string,
): Promise<ManagerPasswordLoginResult> {
  return request.post("/api/auth/login/password", { username, password }, noAuthRetry);
}

export function loginWithTotp(
  loginChallenge: string,
  totpCode: string,
): Promise<ManagerAuthAccess> {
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
  password: string,
  recoveryCode: string,
): Promise<ManagerTotpRecoverySetup> {
  return request.post(
    "/api/auth/recovery/start",
    {
      password,
      recovery_code: recoveryCode,
    },
    noAuthRetry,
  );
}

export function confirmTotpRecovery(
  setupChallenge: string,
  totpCode: string,
): Promise<ManagerTotpRecoveryResult> {
  return request.post(
    "/api/auth/recovery/confirm",
    {
      setup_challenge: setupChallenge,
      totp_code: totpCode,
    },
    noAuthRetry,
  );
}

export function getTotpStatus(): Promise<ManagerTotpStatus> {
  const generation = currentAccountGeneration();
  return request.get<ManagerTotpStatus, ManagerTotpStatus>("/api/auth/totp/status")
    .then((status) => {
      assertAccountGeneration(generation);
      useAuthStore().setTotpState(status.enabled ? "enabled" : "disabled");
      return status;
    });
}

export function startTotpEnrollment(
  currentPassword: string,
): Promise<ManagerTotpSetup> {
  return reauthenticateManager({ scope: "totp_manage", method: "password", password: currentPassword })
    .then(({ approval_ticket }) => request.post("/api/auth/totp/enroll/start", { approval_ticket }, noAuthRetry));
}

export function confirmTotpEnrollmentRequest(
  setupChallenge: string,
  totpCode: string,
): Promise<ManagerTotpLifecycleResult> {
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
): Promise<ManagerTotpSetup> {
  return reauthenticateManager({ scope: "totp_manage", method: "totp", totp_code: currentTotpCode })
    .then(({ approval_ticket }) => request.post("/api/auth/totp/replace/start", { approval_ticket }, noAuthRetry));
}

export function confirmTotpReplacementRequest(
  setupChallenge: string,
  totpCode: string,
): Promise<ManagerTotpLifecycleResult> {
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
): Promise<ManagerTotpLifecycleResult> {
  return reauthenticateManager({ scope: "totp_manage", method: "totp", totp_code: currentTotpCode })
    .then(({ approval_ticket }) => request.post("/api/auth/totp/disable", { approval_ticket }, noAuthRetry));
}

export function getBootstrapStatus(): Promise<ManagerBootstrapStatus> {
  return request.get("/api/auth/bootstrap/status");
}

export function bootstrapWithPassword(
  password: string,
): Promise<ManagerAuthAccess> {
  return request.post("/api/auth/bootstrap", { password }, noAuthRetry);
}

export function rotateManagerPassword(
  currentPassword: string,
  newPassword: string,
  totpCode?: string,
): Promise<ManagerAuthAccess> {
  if (useAuthStore().subject?.role === "user") {
    return request.post(
      "/api/me/password",
      { current_password: currentPassword, new_password: newPassword },
      noAuthRetry,
    );
  }
  const approval = totpCode
    ? reauthenticateManager({ scope: "change_password", method: "totp", totp_code: totpCode })
    : reauthenticateManager({ scope: "change_password", method: "password", password: currentPassword });
  return approval.then(({ approval_ticket }) => request.post(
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
  const approval = totpCode
    ? reauthenticateManager({ scope: "logout_all", method: "totp", totp_code: totpCode })
    : reauthenticateManager({ scope: "logout_all", method: "password", password: currentPassword });
  return approval.then(({ approval_ticket }) => request.post(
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
  loginWithPassword,
  loginWithTotp,
  startTotpRecovery,
  confirmTotpRecovery,
  confirmTotpEnrollmentRequest,
  confirmTotpReplacementRequest,
  disableTotpRequest,
  bootstrapWithPassword,
  rotateManagerPassword,
  logoutRequest,
  logoutAllRequest,
  announceSessionChanged: () => coordination?.announceSessionChanged(),
  announceSessionRevoked: () => coordination?.announceSessionRevoked(),
  onSessionRevoked: navigateToManagerLogin,
  onSubjectInstalled: (subject, changed) => {
    if (changed) navigateForSubject(subject);
  },
});

export const {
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
