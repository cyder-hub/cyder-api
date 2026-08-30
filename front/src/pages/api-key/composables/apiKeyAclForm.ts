import type {
  ApiKeyAclRulePayload,
  ApiKeyAclRuleScope,
  ApiKeyAction,
} from "../../../services/types/apiKeys";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export interface EditableRule {
  id?: number;
  effect: ApiKeyAction;
  scope: ApiKeyAclRuleScope;
  priority: string;
  provider_id: number | null;
  model_id: number | null;
  logical_model_id: number | null;
  is_enabled: boolean;
  description: string;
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
  rule.scope = scope;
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
    const priority = priorityNumber(
      rule.priority,
      t("apiKeyEditModal.alert.invalidNumber"),
    );
    if (priority === null) {
      throw new Error(
        t("apiKeyEditModal.alert.rulePriorityRequired", { index: index + 1 }),
      );
    }
    if (rule.scope === "PROVIDER" && rule.provider_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleProviderRequired", { index: index + 1 }),
      );
    }
    if (rule.scope === "MODEL" && rule.model_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleModelRequired", { index: index + 1 }),
      );
    }
    if (rule.scope === "LOGICAL_MODEL" && rule.logical_model_id == null) {
      throw new Error(
        t("apiKeyEditModal.alert.ruleLogicalModelRequired", {
          index: index + 1,
        }),
      );
    }

    return {
      ...(rule.id ? { id: rule.id } : {}),
      effect: rule.effect,
      scope: rule.scope,
      priority,
      provider_id: rule.scope === "LOGICAL_MODEL" ? null : rule.provider_id,
      model_id: rule.scope === "MODEL" ? rule.model_id : null,
      logical_model_id:
        rule.scope === "LOGICAL_MODEL" ? rule.logical_model_id : null,
      is_enabled: rule.is_enabled,
      description: textOrNull(rule.description),
    };
  });
}
