// ========== Auth Types ==========
import type { AccountSubject } from "../accountScope";

export type User = AccountSubject;

export type ManagerTotpState = "disabled" | "enabled" | "unavailable";

export type ManagerReauthEvidence =
  | "password"
  | "totp"
  | "password_totp"
  | "recovery_totp";

export interface ManagerReauthStatus {
  scope: "logout_all" | "change_password" | "user_create" | "user_password_reset" | "totp_manage" | "secret_governance";
  method: "password" | "totp";
  approval_ticket: string;
  verified_until: number;
}

export interface ManagerAuthAccess {
  access_token: string;
  subject: AccountSubject;
}

export type ManagerPasswordLoginResult =
  | {
      state: "authenticated";
      access_token: string;
      subject: AccountSubject;
    }
  | {
      state: "totp_required";
      login_challenge: string;
      expires_in: number;
    };

export interface ManagerTotpSetup {
  setup_challenge: string;
  manual_secret: string;
  otpauth_uri: string;
  expires_in: number;
}

export interface ManagerTotpRecoverySetup {
  setup_challenge: string;
  manual_secret: string;
  otpauth_uri: string;
  expires_in: number;
}

export interface ManagerTotpLifecycleResult extends ManagerAuthAccess {
  recovery_codes?: string[];
}

export interface ManagerTotpRecoveryResult extends ManagerAuthAccess {
  recovery_codes: string[];
}

export interface ManagerTotpStatus {
  enabled: boolean;
  enabled_at?: number;
}

export interface LogoutAllResult {
  revoked_sessions: number;
}

export type ManagerReauthRequest =
  | { scope: ManagerReauthStatus["scope"]; method: "password"; password: string }
  | { scope: ManagerReauthStatus["scope"]; method: "totp"; totp_code: string };

export type ManagerBootstrapState = "uninitialized" | "ready";

export interface ManagerBootstrapStatus {
  initialized: boolean;
}
