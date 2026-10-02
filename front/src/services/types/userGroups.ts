export type GroupAction = "ALLOW" | "DENY";
export type GroupTargetKind = "PROVIDER" | "MODEL" | "LOGICAL_MODEL";

export interface GroupRule {
  effect: GroupAction;
  target: { target_kind: GroupTargetKind; target_id: number };
}

export interface UserGroupState {
  id: number;
  name: string;
  description: string | null;
  default_action: GroupAction;
  is_enabled: boolean;
  revision: number;
  created_at: number;
  updated_at: number;
  deleted_at: number | null;
}

export interface UserGroup { state: UserGroupState; rules: GroupRule[] }
export interface UserGroupPage { groups: UserGroupState[]; total: number }
export interface GroupUserOption {
  user_id: number;
  username: string;
  nickname: string;
  is_enabled: boolean;
  role: "admin" | "manager" | "user";
  group_ids: number[];
}
export interface GroupUserPage { items: GroupUserOption[]; total: number }
export interface DefaultUserGroupPolicy {
  default_group_id: number | null;
  access_revision: number;
  updated_at: number;
}
export interface UserGroupMembership {
  user_id: number;
  group_ids: number[];
  access_revision: number;
}
export interface GroupDraft {
  name: string;
  description: string | null;
  default_action: GroupAction;
  is_enabled: boolean;
  rules: GroupRule[];
}
export interface UserKeyPolicy {
  max_keys_per_user: number;
  revision: number;
}

export interface GroupTargetOption {
  kind: GroupTargetKind;
  id: number;
  label: string;
  is_enabled: boolean;
}
