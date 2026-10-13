// ========== Auth Types ==========
import type { AccountSubject } from "../accountScope";

export type User = AccountSubject;

export type UserTotpState = "disabled" | "enabled" | "unavailable";

export type ManagerReauthEvidence =
  | "password"
  | "totp"
  | "password_totp"
  | "recovery_totp";

export interface ManagerReauthStatus {
  scope: "logout_all" | "change_password" | "user_create" | "user_password_reset" | "user_role_change" | "user_totp_clear" | "totp_manage" | "secret_governance";
  method: "password" | "totp";
  approval_ticket: string;
  verified_until: number;
}

export interface UserAuthAccess {
  access_token: string;
  subject: AccountSubject;
  performance_log?: import("../performanceState.ts").ClientPerformanceSettings;
}

export type UserPasswordLoginResult =
  | {
      state: "authenticated";
      access_token: string;
      subject: AccountSubject;
      performance_log?: import("../performanceState.ts").ClientPerformanceSettings;
    }
  | {
      state: "totp_required";
      login_challenge: string;
      expires_in: number;
    };

export interface UserTotpSetup {
  setup_challenge: string;
  manual_secret: string;
  otpauth_uri: string;
  expires_in: number;
}

export interface UserTotpRecoverySetup {
  setup_challenge: string;
  manual_secret: string;
  otpauth_uri: string;
  expires_in: number;
}

export interface UserTotpLifecycleResult extends UserAuthAccess {
  recovery_codes?: string[];
}

export interface UserTotpRecoveryResult extends UserAuthAccess {
  recovery_codes: string[];
}

export interface UserTotpStatus {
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
