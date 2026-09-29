export type SelfKeyStatus = "ACTIVE" | "DISABLED" | "EXPIRED";

export interface SelfKey {
  id: number;
  name: string;
  description: string | null;
  revision: number;
  key_prefix: string;
  key_last4: string;
  is_enabled: boolean;
  expires_at: number | null;
  status: SelfKeyStatus;
  can_rotate: boolean;
}

export interface SelfKeyPage {
  items: SelfKey[];
  total: number;
  max_keys_per_user: number;
  policy_revision: number;
  can_create: boolean;
}

export interface SelfKeyCreate {
  name: string;
  description: string | null;
  expires_at: number | null;
}

export interface SelfKeyIssued {
  key: SelfKey;
  api_key: string;
}
