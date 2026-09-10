import type {
  ApiKeyAclRulePayload,
  ApiKeyAclRuleScope,
  ApiKeyAction,
} from "../../../services/types/apiKeys";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export interface EditableRule {
  effect: ApiKeyAction;
  target_kind: ApiKeyAclRuleScope;
  rule_order: string;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled: boolean;
  note: string;
}

function priorityNumber(value: string, invalidNumberMessage: string): number | null {
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) throw new Error(invalidNumberMessage);
  return parsed;
}

function textOrNull(value: string): string | null {
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

export function updateEditableRuleScope(
  rule: EditableRule,
  scope: ApiKeyAclRuleScope,
): void {
  rule.target_kind = scope;
  if (scope === "PROVIDER") {
    rule.model_id = null;
    rule.logical_model_id = null;
  } else if (scope === "MODEL") {
    rule.logical_model_id = null;
  } else {
    rule.provider_id = null;
    rule.model_id = null;
  }
}

export function buildApiKeyAclRulePayloads(
  rules: EditableRule[],
  t: TranslateFn,
): ApiKeyAclRulePayload[] {
  return rules.map((rule, index) => {
    const ruleOrder = priorityNumber(
      rule.rule_order,
      t("apiKeyEditModal.alert.invalidNumber"),
    );
    if (ruleOrder === null || !Number.isInteger(ruleOrder) || ruleOrder !== index + 1) {
      throw new Error(
        t("apiKeyEditModal.alert.rulePriorityRequired", { index: index + 1 }),
      );
    }
    if (rule.target_kind === "PROVIDER" && rule.provider_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleProviderRequired", { index: index + 1 }),
      );
    }
    if (rule.target_kind === "MODEL" && rule.model_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleModelRequired", { index: index + 1 }),
      );
    }
    if (rule.target_kind === "LOGICAL_MODEL" && rule.logical_model_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleLogicalModelRequired", {
          index: index + 1,
        }),
      );
    }

    return {
      rule_order: ruleOrder,
      effect: rule.effect,
      target_kind: rule.target_kind,
      provider_id: rule.target_kind === "PROVIDER" ? rule.provider_id : null,
      model_id: rule.target_kind === "MODEL" ? rule.model_id : null,
      logical_model_id:
        rule.target_kind === "LOGICAL_MODEL" ? rule.logical_model_id : null,
      is_enabled: rule.is_enabled,
      note: textOrNull(rule.note),
    };
  });
}
