import { computed, ref, watch, type ComputedRef, type Ref } from "vue";

import * as apiKeyService from "@/services/apiKeys";
import {
  isManagerReauthCancelled,
  runWithSecretGovernanceReauth,
} from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import type {
  ApiKeyAclRule,
  ApiKeyAclRulePayload,
  ApiKeyAction,
  ApiKeyAclRuleScope,
  ApiKeyCreatePayload,
  ApiKeyDetail,
  ApiKeyItem,
  ApiKeyReveal,
  ApiKeyUpdatePayload,
  AccountCurrency,
  CreditReplenishmentPlanCreatePayload,
  LogicalModelDetail,
  ModelSummaryItem,
  ProviderSummaryItem,
} from "@/services/types";
import type { ApiKeyEditSuccessPayload } from "../types";
import {
  buildApiKeyAclRulePayloads,
  updateEditableRuleScope,
  type EditableRule,
} from "./apiKeyAclForm";
import { normalizeApiKeyMutationError } from "./apiKeyErrors";
import {
  buildCreditPlanPayload,
  CreditMoneyValidationError,
  emptyCreditPlanDraft,
  parseCreditMoneyInput,
  type CreditPlanDraft,
} from "./creditAccountState";

type TranslateFn = (key: string, named?: Record<string, unknown>) => string;

export interface EditingApiKeyData {
  id: number | null;
  name: string;
  description: string;
  default_action: ApiKeyAction;
  is_enabled: boolean;
  expires_at: string;
  rate_limit_rpm: string;
  max_concurrent_requests: string;
  quota_daily_requests: string;
  quota_daily_tokens: string;
  quota_monthly_tokens: string;
  acl_rules: EditableRule[];
  credit_currency: AccountCurrency;
  opening_balance: string;
  has_replenishment_plan: boolean;
  credit_plan: CreditPlanDraft;
}

interface UseApiKeyEditDialogOptions {
  isOpen: Readonly<Ref<boolean>>;
  initialData: Readonly<Ref<ApiKeyDetail | null>>;
  providers: Readonly<Ref<ProviderSummaryItem[]>>;
  models: Readonly<Ref<ModelSummaryItem[]>>;
  logicalModels: Readonly<Ref<LogicalModelDetail[]>>;
  t: TranslateFn;
  close: () => void;
  emitSaveSuccess: (payload: ApiKeyEditSuccessPayload) => void;
}

interface UseApiKeyGovernanceOptions {
  t: TranslateFn;
  apiKeys: ComputedRef<ApiKeyItem[]>;
  selectedKeyId: Ref<number | null>;
  selectedDetail: Ref<ApiKeyDetail | null>;
  setIssuedSecret: (reveal: ApiKeyReveal | null) => void;
  clearRevealedSecret: () => void;
  refreshList: (preferredSelectedId: number | null) => Promise<number | null>;
  refreshDetail: (id: number | null) => Promise<void>;
}

function getEmptyRule(): EditableRule {
  return {
    effect: "ALLOW",
    target_kind: "PROVIDER",
    rule_order: "1",
    provider_id: null,
    model_id: null,
    logical_model_id: null,
    is_enabled: true,
    note: "",
  };
}

export function getEmptyEditingData(): EditingApiKeyData {
  return {
    id: null,
    name: "",
    description: "",
    default_action: "ALLOW",
    is_enabled: true,
    expires_at: "",
    rate_limit_rpm: "",
    max_concurrent_requests: "10",
    quota_daily_requests: "",
    quota_daily_tokens: "",
    quota_monthly_tokens: "",
    acl_rules: [],
    credit_currency: "CNY",
    opening_balance: "0",
    has_replenishment_plan: false,
    credit_plan: emptyCreditPlanDraft(),
  };
}

function toInputNumber(value: number | null | undefined): string {
  return value === null || value === undefined ? "" : String(value);
}

export function toLocalDatetimeInput(value: number | null | undefined): string {
  if (!value) {
    return "";
  }
  const date = new Date(value);
  const offset = date.getTimezoneOffset() * 60_000;
  return new Date(date.getTime() - offset).toISOString().slice(0, 16);
}

export function fromLocalDatetimeInput(value: string | number | null | undefined): number | null {
  if (value === null || value === undefined) {
    return null;
  }

  const normalizedValue = String(value).trim();
  if (!normalizedValue) {
    return null;
  }

  const timestamp = new Date(normalizedValue).getTime();
  return Number.isFinite(timestamp) ? timestamp : null;
}

export function numberOrNull(
  value: string | number | null | undefined,
  invalidNumberMessage = "Invalid number.",
): number | null {
  if (value === null || value === undefined || value === "") {
    return null;
  }

  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error(invalidNumberMessage);
    }
    return value;
  }

  const trimmed = value.trim();
  if (!trimmed) {
    return null;
  }

  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed)) {
    throw new Error(invalidNumberMessage);
  }
  return parsed;
}

function textOrNull(value: string): string | null {
  const trimmed = value.trim();
  return trimmed ? trimmed : null;
}

export function useApiKeyEditDialog(options: UseApiKeyEditDialogOptions) {
  const isSubmitting = ref(false);
  const editingData = ref<EditingApiKeyData>(getEmptyEditingData());

  const actionOptions = computed(() =>
    (["ALLOW", "DENY"] as ApiKeyAction[]).map((value) => ({
      value,
      label: options.t(`apiKeyEditModal.action.${value}`),
    })),
  );

  const scopeOptions = computed(() =>
    (["PROVIDER", "MODEL", "LOGICAL_MODEL"] as ApiKeyAclRuleScope[]).map((value) => ({
      value,
      label: options.t(`apiKeyEditModal.scope.${value}`),
    })),
  );

  const providerOptions = computed(() =>
    options.providers.value.map((item) => ({
      value: item.id,
      label: `${item.name} (${item.provider_key})`,
      models: options.models.value
        .filter((modelItem) => modelItem.provider_id === item.id)
        .map((modelItem) => ({
          value: modelItem.id,
          label: modelItem.public_name,
          providerId: item.id,
        })),
    })),
  );

  const modelToProviderMap = computed(() => {
    const map = new Map<number, number>();
    for (const provider of providerOptions.value) {
      for (const model of provider.models) {
        map.set(model.value, provider.value);
      }
    }
    return map;
  });

  const allModelOptions = computed(() =>
    providerOptions.value.flatMap((provider) =>
      provider.models.map((model) => ({
        value: model.value,
        label: `${provider.label} / ${model.label}`,
        providerId: provider.value,
      })),
    ),
  );

  const logicalModelOptions = computed(() =>
    options.logicalModels.value
      .map((item) => {
        const target = options.models.value.find((model) => model.id === item.target_model_id);
        return {
          value: item.id,
          label: item.public_name,
          targetLabel: target ? `${target.provider_key}/${target.public_name}` : "",
          isEnabled: item.is_enabled,
          targetEnabled: target?.is_enabled ?? false,
          providerEnabled: target?.provider_enabled ?? false,
        };
      })
      .sort((left, right) => left.label.localeCompare(right.label)),
  );

  function clearQuotaLimits() {
    editingData.value.quota_daily_requests = "";
    editingData.value.quota_daily_tokens = "";
    editingData.value.quota_monthly_tokens = "";
  }

  function normalizeEditableRule(rule: ApiKeyAclRule): EditableRule {
    return {
      effect: rule.effect,
      target_kind: rule.target_kind,
      rule_order: String(rule.rule_order),
      provider_id:
        rule.provider_id ??
        (rule.model_id ? modelToProviderMap.value.get(rule.model_id) ?? null : null),
      model_id: rule.model_id,
      logical_model_id: rule.logical_model_id,
      is_enabled: rule.is_enabled,
      note: rule.note ?? "",
    };
  }

  function resetEditingData() {
    if (!options.initialData.value) {
      editingData.value = getEmptyEditingData();
      return;
    }

    editingData.value = {
      id: options.initialData.value.id,
      name: options.initialData.value.name,
      description: options.initialData.value.description ?? "",
      default_action: options.initialData.value.default_action,
      is_enabled: options.initialData.value.is_enabled,
      expires_at: toLocalDatetimeInput(options.initialData.value.expires_at),
      rate_limit_rpm: toInputNumber(options.initialData.value.rate_limit_rpm),
      max_concurrent_requests: toInputNumber(
        options.initialData.value.max_concurrent_requests,
      ),
      quota_daily_requests: toInputNumber(options.initialData.value.quota_daily_requests),
      quota_daily_tokens: toInputNumber(options.initialData.value.quota_daily_tokens),
      quota_monthly_tokens: toInputNumber(options.initialData.value.quota_monthly_tokens),
      acl_rules: options.initialData.value.acl_rules.map(normalizeEditableRule),
      credit_currency: options.initialData.value.credit_account.currency_code,
      opening_balance: "0",
      has_replenishment_plan: false,
      credit_plan: emptyCreditPlanDraft(),
    };
  }

  function addRule() {
    const rule = getEmptyRule();
    rule.rule_order = String(editingData.value.acl_rules.length + 1);
    editingData.value.acl_rules.push(rule);
  }

  function removeRule(index: number) {
    editingData.value.acl_rules.splice(index, 1);
    editingData.value.acl_rules.forEach((rule, ruleIndex) => {
      rule.rule_order = String(ruleIndex + 1);
    });
  }

  function updateRuleScope(index: number, scope: string) {
    const rule = editingData.value.acl_rules[index];
    updateEditableRuleScope(rule, scope as ApiKeyAclRuleScope);
  }

  function updateRuleProvider(index: number, providerId: string) {
    const rule = editingData.value.acl_rules[index];
    rule.provider_id = providerId === "none" ? null : Number(providerId);

    if (rule.target_kind === "MODEL" && rule.model_id) {
      const isStillVisible = modelOptionsForRule(rule).some(
        (option) => option.value === rule.model_id,
      );
      if (!isStillVisible) {
        rule.model_id = null;
      }
    }
  }

  function modelOptionsForRule(rule: EditableRule) {
    if (rule.provider_id == null) {
      return allModelOptions.value;
    }
    const provider = providerOptions.value.find((item) => item.value === rule.provider_id);
    return provider?.models ?? [];
  }

  function logicalModelOptionForRule(rule: EditableRule) {
    return logicalModelOptions.value.find(
      (item) => item.value === rule.logical_model_id,
    );
  }

  function buildRulePayloads(): ApiKeyAclRulePayload[] {
    return buildApiKeyAclRulePayloads(editingData.value.acl_rules, options.t);
  }

  async function handleCommit() {
    if (!editingData.value.name.trim()) {
      toastController.error(options.t("apiKeyEditModal.alert.nameRequired"));
      return;
    }

    try {
      isSubmitting.value = true;
      const payloadBase = {
        name: editingData.value.name.trim(),
        description: textOrNull(editingData.value.description),
        default_action: editingData.value.default_action,
        is_enabled: editingData.value.is_enabled,
        expires_at: fromLocalDatetimeInput(editingData.value.expires_at),
        rate_limit_rpm: numberOrNull(
          editingData.value.rate_limit_rpm,
          options.t("apiKeyEditModal.alert.invalidNumber"),
        ),
        max_concurrent_requests: numberOrNull(
          editingData.value.max_concurrent_requests,
          options.t("apiKeyEditModal.alert.invalidNumber"),
        ),
        quota_daily_requests: numberOrNull(
          editingData.value.quota_daily_requests,
          options.t("apiKeyEditModal.alert.invalidNumber"),
        ),
        quota_daily_tokens: numberOrNull(
          editingData.value.quota_daily_tokens,
          options.t("apiKeyEditModal.alert.invalidNumber"),
        ),
        quota_monthly_tokens: numberOrNull(
          editingData.value.quota_monthly_tokens,
          options.t("apiKeyEditModal.alert.invalidNumber"),
        ),
        acl_rules: buildRulePayloads(),
      };

      if (editingData.value.id) {
        const expectedRevision = options.initialData.value?.revision;
        if (expectedRevision === undefined) {
          throw new Error("API Key revision is unavailable");
        }
        const response = await apiKeyService.updateApiKey(
          editingData.value.id,
          {
            ...payloadBase,
            expected_revision: expectedRevision,
          } as ApiKeyUpdatePayload,
        );
        options.emitSaveSuccess({ detail: response });
      } else {
        const replenishmentPlan: CreditReplenishmentPlanCreatePayload | null =
          editingData.value.has_replenishment_plan
            ? buildCreditPlanPayload(editingData.value.credit_plan)
            : null;
        const createPayload: ApiKeyCreatePayload = {
          ...payloadBase,
          credit_account: {
            currency_code: editingData.value.credit_currency,
            opening_balance_micros: parseCreditMoneyInput(
              editingData.value.opening_balance,
              { allowZero: true },
            ),
            replenishment_plan: replenishmentPlan,
          },
        };
        const response = await runWithSecretGovernanceReauth(() =>
          apiKeyService.createApiKey(createPayload),
        );
        options.emitSaveSuccess(response);
      }

      toastController.success(options.t("apiKeyEditModal.alert.saveSuccess"));
      options.close();
    } catch (error: unknown) {
      if (isManagerReauthCancelled(error)) return;
      if (error instanceof CreditMoneyValidationError) {
        toastController.error(
          options.t(`creditAccount.validation.${error.code}`),
        );
        return;
      }
      if (error instanceof Error && error.message === "CAP_BELOW_GRANT") {
        toastController.error(options.t("creditAccount.validation.CAP_BELOW_GRANT"));
        return;
      }
      const normalized = normalizeApiKeyMutationError(
        error,
        options.t("common.unknownError"),
      );
      if (normalized.committedRuntimeFailure) {
        const { id, updatedAt } = normalized.committedRuntimeFailure;
        try {
          const detail = await apiKeyService.getApiKeyDetail(id);
          options.emitSaveSuccess({ detail });
          toastController.warn(
            options.t("apiKeyEditModal.alert.committedTitle"),
            options.t("apiKeyEditModal.alert.committedDescription", {
              id,
              updatedAt,
            }),
          );
        } catch (reloadError) {
          options.close();
          toastController.warn(
            options.t("apiKeyEditModal.alert.committedTitle"),
            options.t("apiKeyEditModal.alert.committedReloadFailed", {
              id,
              updatedAt,
              error: normalizeError(
                reloadError,
                options.t("common.unknownError"),
              ).message,
            }),
          );
        }
        return;
      }
      const fallback = options.t("apiKeyEditModal.alert.saveFailed", {
        error: normalized.message,
      });
      toastController.error(fallback);
    } finally {
      isSubmitting.value = false;
    }
  }

  watch(
    () => options.isOpen.value,
    (isOpen) => {
      if (isOpen) {
        resetEditingData();
      }
    },
  );

  return {
    isSubmitting,
    editingData,
    actionOptions,
    scopeOptions,
    providerOptions,
    logicalModelOptions,
    clearQuotaLimits,
    addRule,
    removeRule,
    updateRuleScope,
    updateRuleProvider,
    modelOptionsForRule,
    logicalModelOptionForRule,
    handleCommit,
  };
}

export function useApiKeyGovernance(options: UseApiKeyGovernanceOptions) {
  const showEditDialog = ref(false);
  const editingDetail = ref<ApiKeyDetail | null>(null);

  async function handleStartEditing(id?: number) {
    if (!id) {
      editingDetail.value = null;
      showEditDialog.value = true;
      return;
    }

    try {
      editingDetail.value =
        options.selectedDetail.value?.id === id
          ? options.selectedDetail.value
          : await apiKeyService.getApiKeyDetail(id);
      showEditDialog.value = true;
    } catch (err: unknown) {
      toastController.error(
        options.t("apiKeyPage.loadEditFailed", {
          error: normalizeError(err, options.t("common.unknownError")).message,
        }),
      );
    }
  }

  async function handleSaveSuccess(payload: ApiKeyEditSuccessPayload) {
    options.selectedKeyId.value = payload.detail.id;
    options.selectedDetail.value = payload.detail;
    editingDetail.value = null;
    showEditDialog.value = false;
    if (payload.reveal) {
      options.setIssuedSecret(payload.reveal);
    }
    await options.refreshList(payload.detail.id);
  }

  async function handleRotateKey(id: number): Promise<boolean> {
    try {
      options.setIssuedSecret(
        await runWithSecretGovernanceReauth(() =>
          apiKeyService.rotateApiKey(id, {
            expected_revision:
              options.apiKeys.value.find((item) => item.id === id)?.revision ?? -1,
          }),
        ),
      );
      await options.refreshList(id);
      await options.refreshDetail(id);
      return true;
    } catch (err: unknown) {
      if (isManagerReauthCancelled(err)) return false;
      const fallback = options.t("apiKeyPage.rotateFailed", {
        error: normalizeError(err, options.t("common.unknownError")).message,
      });
      toastController.error(fallback);
      return false;
    }
  }

  async function handleSetKeySecret(id: number, apiKey: string): Promise<boolean> {
    try {
      const reveal = await runWithSecretGovernanceReauth(() =>
        apiKeyService.setApiKeySecret(id, { api_key: apiKey }),
      );
      await options.refreshList(id);
      await options.refreshDetail(id);
      options.setIssuedSecret(reveal);
      return true;
    } catch (err: unknown) {
      if (isManagerReauthCancelled(err)) return false;
      toastController.error(
        options.t("apiKeyPage.setSecret.failed", {
          error: normalizeError(err, options.t("common.unknownError")).message,
        }),
      );
      return false;
    }
  }

  async function handleDeleteKey(id: number): Promise<boolean> {
    try {
      await runWithSecretGovernanceReauth(() =>
        apiKeyService.deleteApiKey(id, {
          expected_revision:
            options.apiKeys.value.find((item) => item.id === id)?.revision ?? -1,
        }),
      );
      if (options.selectedKeyId.value === id) {
        options.selectedKeyId.value = null;
        options.selectedDetail.value = null;
        options.clearRevealedSecret();
      }
      const nextSelectedId = await options.refreshList(null);
      await options.refreshDetail(nextSelectedId);
      return true;
    } catch (err: unknown) {
      if (isManagerReauthCancelled(err)) return false;
      const fallback = options.t("apiKeyPage.deleteFailed", {
        error: normalizeError(err, options.t("common.unknownError")).message,
      });
      toastController.error(fallback);
      return false;
    }
  }

  return {
    showEditDialog,
    editingDetail,
    handleStartEditing,
    handleSaveSuccess,
    handleRotateKey,
    handleSetKeySecret,
    handleDeleteKey,
  };
}
