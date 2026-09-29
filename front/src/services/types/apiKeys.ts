// API Keys belong to Users; these ACL types are shared by User Key operations.
export type ApiKeyAction = "ALLOW" | "DENY";
export type ApiKeyAclRuleScope = "PROVIDER" | "MODEL" | "LOGICAL_MODEL";

export interface ApiKeyAclRule {
  rule_order: number;
  effect: ApiKeyAction;
  target_kind: ApiKeyAclRuleScope;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled: boolean;
  note: string | null;
}

export interface ApiKeyAclRulePayload {
  rule_order: number;
  effect: ApiKeyAction;
  target_kind: ApiKeyAclRuleScope;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled?: boolean;
  note?: string | null;
}
