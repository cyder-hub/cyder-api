import type {
  ProviderCredentialSummary,
  ProviderBootstrapPayload,
  ProviderBootstrapResponse,
  ProviderCheckResponse,
  ProviderUpdatePayload,
  BillingMode,
  ChannelDefinition,
  ModelKind,
  ProviderBalanceAuthType,
  ProviderBalanceQueryConfig,
  ProviderBalanceQueryOptions,
} from "@/services/types";
import type {
  EditingProviderData,
  LocalEditableModelItem,
  LocalProviderCredentialItem,
} from "../types";
import {
  buildChannelConfig,
  createChannelConfigDraft,
  type ChannelConfigDraft,
} from "./channelContract.ts";

export interface ProviderBootstrapPreviewState {
  provider_name?: string;
  provider_key?: string;
}

export interface ProviderBootstrapFormState
  extends ProviderBootstrapPreviewState,
    ChannelConfigDraft {
  public_name: string;
  api_key_description: string;
  provider_name: string;
  provider_key: string;
  upstream_model_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
}

export interface ProviderBalanceQueryFormState {
  enabled: boolean;
  url: string;
  auth_type: ProviderBalanceAuthType;
  currency: string;
  use_proxy: boolean;
  expression: string;
  baseline: ProviderBalanceQueryConfig | null;
}

export type ProviderBalanceQueryValidationField =
  | "options"
  | "url"
  | "auth_type"
  | "currency"
  | "expression";

export interface ProviderBalanceQueryValidationIssue {
  field: ProviderBalanceQueryValidationField;
  code:
    | "OPTIONS_UNAVAILABLE"
    | "URL_REQUIRED"
    | "URL_INVALID"
    | "URL_TOO_LONG"
    | "AUTH_TYPE_INVALID"
    | "CURRENCY_REQUIRED"
    | "CURRENCY_INVALID"
    | "EXPRESSION_REQUIRED"
    | "EXPRESSION_TOO_LONG";
}

const DEFAULT_PROVIDER_BALANCE_AUTH_TYPE: ProviderBalanceAuthType =
  "BEARER_API_KEY";
export const PROVIDER_BALANCE_UI_CURRENCIES = ["CNY", "USD"] as const;

function cloneProviderBalanceQueryConfig(
  config: ProviderBalanceQueryConfig | null | undefined,
): ProviderBalanceQueryConfig | null {
  return config ? { ...config } : null;
}

export function createProviderBalanceQueryFormState(
  config?: ProviderBalanceQueryConfig | null,
): ProviderBalanceQueryFormState {
  const baseline = cloneProviderBalanceQueryConfig(config);
  return {
    enabled: baseline !== null,
    url: baseline?.url ?? "",
    auth_type: baseline?.auth_type ?? DEFAULT_PROVIDER_BALANCE_AUTH_TYPE,
    currency: baseline?.currency ?? "",
    use_proxy: baseline?.use_proxy ?? false,
    expression: baseline?.expression ?? "",
    baseline,
  };
}

export function setProviderBalanceQueryEnabled(
  state: ProviderBalanceQueryFormState,
  enabled: boolean,
): void {
  state.enabled = enabled;
  if (enabled && !state.auth_type) {
    state.auth_type = DEFAULT_PROVIDER_BALANCE_AUTH_TYPE;
  }
}

export function resetProviderBalanceQueryFormState(
  state: ProviderBalanceQueryFormState,
  config: ProviderBalanceQueryConfig | null = state.baseline,
): void {
  Object.assign(state, createProviderBalanceQueryFormState(config));
}

export function rebaseProviderBalanceQueryFormState(
  state: ProviderBalanceQueryFormState,
  config: ProviderBalanceQueryConfig | null,
): void {
  state.baseline = cloneProviderBalanceQueryConfig(config);
}

export function getProviderBalanceCurrencyOptions(
  options: ProviderBalanceQueryOptions | null,
): string[] {
  const activeCodes = new Set(
    options?.currency_registry.active_codes ?? [],
  );
  return PROVIDER_BALANCE_UI_CURRENCIES.filter((code) =>
    activeCodes.has(code),
  );
}

export function isProviderRevisionConflict(error: unknown): boolean {
  if (typeof error !== "object" || error === null || !("response" in error)) {
    return false;
  }
  const response = (
    error as {
      response?: { status?: number; data?: { code?: unknown; symbol?: unknown } };
    }
  ).response;
  return (
    response?.status === 409 &&
    response.data?.code === 1216 &&
    response.data.symbol === "PROVIDER_REVISION_CONFLICT"
  );
}

export function providerUpdateErrorMessage(
  error: unknown,
  fallback: string,
): string {
  if (typeof error === "object" && error !== null && "response" in error) {
    const response = (
      error as { response?: { data?: { msg?: unknown } } }
    ).response;
    if (typeof response?.data?.msg === "string" && response.data.msg.trim()) {
      return response.data.msg.trim();
    }
  }
  if (error instanceof Error && error.message.trim()) {
    return error.message;
  }
  return fallback;
}

function normalizedProviderBalanceQueryConfig(
  state: ProviderBalanceQueryFormState,
): ProviderBalanceQueryConfig | null {
  if (!state.enabled) return null;
  return {
    url: state.url.trim(),
    auth_type: state.auth_type,
    currency: state.currency,
    use_proxy: state.use_proxy,
    expression: state.expression.trim(),
  };
}

function sameProviderBalanceQueryConfig(
  left: ProviderBalanceQueryConfig | null,
  right: ProviderBalanceQueryConfig | null,
): boolean {
  if (left === null || right === null) return left === right;
  return (
    left.url === right.url &&
    left.auth_type === right.auth_type &&
    left.currency === right.currency &&
    left.use_proxy === right.use_proxy &&
    left.expression === right.expression
  );
}

export function buildProviderBalanceQueryMutation(
  state: ProviderBalanceQueryFormState,
): ProviderBalanceQueryConfig | null | undefined {
  const current = normalizedProviderBalanceQueryConfig(state);
  return sameProviderBalanceQueryConfig(current, state.baseline)
    ? undefined
    : current;
}

function utf8Length(value: string): number {
  return new TextEncoder().encode(value).length;
}

export function validateProviderBalanceQueryFormState(
  state: ProviderBalanceQueryFormState,
  options: ProviderBalanceQueryOptions | null,
): ProviderBalanceQueryValidationIssue | null {
  if (!state.enabled) return null;
  const currencyOptions = getProviderBalanceCurrencyOptions(options);
  if (
    !options ||
    options.auth_types.length === 0 ||
    currencyOptions.length === 0
  ) {
    return { field: "options", code: "OPTIONS_UNAVAILABLE" };
  }

  const url = state.url.trim();
  if (!url) return { field: "url", code: "URL_REQUIRED" };
  if (utf8Length(url) > 4096) {
    return { field: "url", code: "URL_TOO_LONG" };
  }
  if (/[\u0000-\u001f\u007f]/.test(state.url) || url.includes("#")) {
    return { field: "url", code: "URL_INVALID" };
  }
  try {
    const parsed = new URL(url);
    if (
      (parsed.protocol !== "http:" && parsed.protocol !== "https:") ||
      !parsed.hostname ||
      parsed.username ||
      parsed.password
    ) {
      return { field: "url", code: "URL_INVALID" };
    }
  } catch {
    return { field: "url", code: "URL_INVALID" };
  }

  if (!options.auth_types.includes(state.auth_type)) {
    return { field: "auth_type", code: "AUTH_TYPE_INVALID" };
  }
  if (!state.currency) {
    return { field: "currency", code: "CURRENCY_REQUIRED" };
  }
  if (!currencyOptions.includes(state.currency)) {
    return { field: "currency", code: "CURRENCY_INVALID" };
  }

  const expression = state.expression.trim();
  if (!expression) {
    return { field: "expression", code: "EXPRESSION_REQUIRED" };
  }
  if (utf8Length(expression) > 2048) {
    return { field: "expression", code: "EXPRESSION_TOO_LONG" };
  }
  return null;
}

export function createProviderBootstrapFormState(
  definition: ChannelDefinition,
  editingData?: Partial<EditingProviderData> | null,
): ProviderBootstrapFormState {
  return {
    ...createChannelConfigDraft(definition, editingData?.channel_config),
    public_name: "",
    api_key_description: "",
    provider_name: trimText(editingData?.name),
    provider_key: trimText(editingData?.provider_key),
    upstream_model_name: "",
    model_kind: "CHAT",
    billing_mode: "FREE",
  };
}

export function syncProviderBootstrapFormState(
  form: ProviderBootstrapFormState,
  definition: ChannelDefinition,
  editingData?: Partial<EditingProviderData> | null,
): ProviderBootstrapFormState {
  if (!editingData) {
    return form;
  }

  Object.assign(
    form,
    createChannelConfigDraft(definition, editingData.channel_config),
  );
  form.provider_name = trimText(editingData.name);
  form.provider_key = trimText(editingData.provider_key);

  return form;
}

function trimText(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function mapCreatedModel(
  model:
    | {
        id?: number;
        revision?: number;
        public_name?: string;
        upstream_model_name?: string | null;
        model_kind?: ModelKind;
        billing_mode?: BillingMode;
        is_enabled?: boolean;
        direct_access_enabled?: boolean;
      }
    | null
    | undefined,
): LocalEditableModelItem {
  return {
    id: model?.id ?? null,
    revision: model?.revision ?? 0,
    public_name: model?.public_name ?? "",
    upstream_model_name: model?.upstream_model_name ?? null,
    model_kind: model?.model_kind ?? "CHAT",
    billing_mode: model?.billing_mode ?? "FREE",
    is_enabled: model?.is_enabled ?? true,
    is_direct_access_enabled: model?.direct_access_enabled ?? true,
    isEditing: false,
    checkStatus: "unchecked",
  };
}

export function mapProviderCredentialSummary(
  key: ProviderCredentialSummary | null | undefined,
): LocalProviderCredentialItem | null {
  if (!key) return null;
  return {
    id: key.id,
    provider_id: key.provider_id,
    credential_form: key.credential_form,
    description: key.description ?? null,
    key_prefix: key.key_prefix,
    key_last4: key.key_last4,
    is_enabled: key.is_enabled,
    created_at: key.created_at,
    updated_at: key.updated_at,
    checkStatus: "unchecked",
  };
}

export function createEmptyEditingProviderData(
  definition: ChannelDefinition,
): EditingProviderData {
  return {
    id: null,
    revision: 0,
    name: "",
    provider_key: "",
    is_enabled: true,
    credential_selection_mode: "QUEUE",
    channel_type: definition.channel_type,
    config_structure_version: definition.config_structure_version,
    channel_config: buildChannelConfig(
      createChannelConfigDraft(definition),
      definition,
    ),
    balance_query_config: null,
    models: [],
    provider_credentials: [],
  };
}

export function buildProviderBootstrapPayload(
  form: ProviderBootstrapFormState,
  definition: ChannelDefinition,
  credential: string,
  saveAndTest = false,
): ProviderBootstrapPayload {
  const payload: ProviderBootstrapPayload = {
    provider_key: trimText(form.provider_key),
    name: trimText(form.provider_name),
    channel_type: definition.channel_type,
    channel_config: buildChannelConfig(form, definition),
    credential,
    model_name: trimText(form.public_name),
    model_kind: form.model_kind,
    billing_mode: form.billing_mode,
    perform_check: !!saveAndTest,
  };

  const upstreamModelName = trimText(form.upstream_model_name);
  if (upstreamModelName) {
    payload.real_model_name = upstreamModelName;
  }

  const apiKeyDescription = trimText(form.api_key_description);
  if (apiKeyDescription) {
    payload.credential_description = apiKeyDescription;
  }

  return payload;
}

export function buildProviderUpdatePayload(
  editingData: EditingProviderData,
  form: ProviderBootstrapFormState,
  definition: ChannelDefinition,
  balanceQueryConfig?: ProviderBalanceQueryConfig | null,
): ProviderUpdatePayload {
  const payload: ProviderUpdatePayload = {
    expected_revision: editingData.revision,
    name: trimText(form.provider_name) || trimText(editingData.name),
    is_enabled: editingData.is_enabled,
    credential_selection_mode: editingData.credential_selection_mode,
    channel_type: definition.channel_type,
    channel_config: buildChannelConfig(form, definition),
  };
  if (balanceQueryConfig !== undefined) {
    payload.balance_query_config = balanceQueryConfig;
  }
  return payload;
}

export function buildProviderBootstrapPreview(
  form: ProviderBootstrapPreviewState,
  response: ProviderBootstrapResponse | null = null,
): {
  provider_name: string;
  provider_key: string;
} {
  const providerName =
    trimText(response?.provider.name) ||
    trimText(form.provider_name) ||
    "Provider";

  const providerKey =
    trimText(response?.provider.provider_key) ||
    trimText(form.provider_key);

  return {
    provider_name: providerName,
    provider_key: providerKey,
  };
}

export function hydrateEditingProviderDataFromBootstrap(
  editingData: EditingProviderData,
  response: ProviderBootstrapResponse | null | undefined,
): EditingProviderData {
  if (!editingData || !response) {
    return editingData;
  }

  const provider = response.provider;
  const preview = buildProviderBootstrapPreview(
    {
      provider_name: editingData.name,
      provider_key: editingData.provider_key,
    },
    response,
  );

  editingData.id = provider.id;
  editingData.revision = provider.revision;

  editingData.name =
    trimText(provider.name) || preview.provider_name || editingData.name;
  editingData.provider_key =
    trimText(provider.provider_key) ||
    preview.provider_key ||
    editingData.provider_key;
  editingData.is_enabled = provider.is_enabled;
  editingData.credential_selection_mode = provider.credential_selection_mode;
  editingData.channel_type = provider.channel_type;
  editingData.config_structure_version = provider.config_structure_version;
  editingData.channel_config = provider.channel_config;
  editingData.balance_query_config = cloneProviderBalanceQueryConfig(
    provider.balance_query_config,
  );

  if (response.created_credential) {
    const normalizedKey = mapProviderCredentialSummary(response.created_credential);
    if (!normalizedKey) return editingData;
    const existingIndex = editingData.provider_credentials.findIndex(
      (item) => item.id === normalizedKey.id,
    );

    if (existingIndex >= 0) {
      editingData.provider_credentials.splice(existingIndex, 1, normalizedKey);
    } else {
      editingData.provider_credentials.push(normalizedKey);
    }
  }

  if (response.created_model) {
    const normalizedModel = mapCreatedModel(response.created_model);
    const existingIndex =
      normalizedModel.id === null
        ? -1
        : editingData.models.findIndex((item) => item.id === normalizedModel.id);

    if (existingIndex >= 0) {
      editingData.models.splice(existingIndex, 1, normalizedModel);
    } else {
      editingData.models.push(normalizedModel);
    }
  }

  return editingData;
}

export function normalizeBootstrapCheckResult(
  checkResult: ProviderCheckResponse | null | undefined,
): {
  ok: boolean;
  message: string;
} | null {
  return checkResult
    ? { ok: checkResult.success, message: checkResult.message.trim() }
    : null;
}
