import type {
  ApiKeyAclRule,
  ApiKeyAction,
} from "../../../services/types/apiKeys";
import type { LogicalModelDetail } from "../../../services/types/logicalModels";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export function defaultActionExplanation(action: ApiKeyAction, t: TranslateFn) {
  return t(`apiKeyEditModal.defaultActionHelp.${action}`);
}

export function aclRuleTarget(
  rule: ApiKeyAclRule,
  providerNameById: Map<number, string>,
  modelNameById: Map<number, string>,
  logicalModelById: Map<number, LogicalModelDetail>,
  t: TranslateFn,
) {
  if (rule.target_kind === "PROVIDER") {
    return providerNameById.get(rule.provider_id ?? -1) ?? t("common.notAvailable");
  }
  if (rule.target_kind === "LOGICAL_MODEL") {
    const logicalModel = logicalModelById.get(rule.logical_model_id ?? -1);
    return logicalModel
      ? t("apiKeyPage.rule.logicalTarget", {
          name: logicalModel.logical_model.public_name,
          id: logicalModel.logical_model.id,
        })
      : t("apiKeyPage.rule.logicalMissing", {
          id: rule.logical_model_id ?? "—",
        });
  }
  return modelNameById.get(rule.model_id ?? -1) ?? t("common.notAvailable");
}

export function logicalAclRuleSummary(
  rule: ApiKeyAclRule,
  logicalModelById: Map<number, LogicalModelDetail>,
  t: TranslateFn,
): string | null {
  if (rule.target_kind !== "LOGICAL_MODEL") return null;
  const logicalModel = logicalModelById.get(rule.logical_model_id ?? -1);
  if (!logicalModel) return null;
  return t("apiKeyPage.rule.logicalSummary", {
    target: `${logicalModel.target.provider.provider_key}/${logicalModel.target.public_name}`,
    status: t(
      logicalModel.logical_model.is_enabled
        ? "apiKeyPage.rule.logicalEnabled"
        : "apiKeyPage.rule.logicalDisabled",
    ),
  });
}
