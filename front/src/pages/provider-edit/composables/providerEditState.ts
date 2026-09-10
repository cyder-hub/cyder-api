import type {
  ProviderCredentialSummary,
  ProviderBootstrapPayload,
  ProviderBootstrapResponse,
  ModelSourceConfigSummary,
  UpstreamSource,
  ProviderUpdatePayload,
  BillingMode,
  ModelKind,
  UpstreamProfileType,
} from "@/services/types";
import type {
  EditingProviderData,
  LocalEditableModelItem,
  LocalProviderCredentialItem,
} from "../types";
import {
  buildSourceCreatePayload,
  createProviderSourceDraft,
  type ProviderSourceDraft,
} from "./sourceProfileContract.ts";

export interface ProviderBootstrapPreviewState {
  profile_type: UpstreamProfileType;
  provider_name?: string;
  provider_key?: string;
  name?: string;
  key?: string;
  public_name?: string;
}

export interface ProviderBootstrapFormState
  extends ProviderBootstrapPreviewState,
    ProviderSourceDraft {
  api_key: string;
  public_name: string;
  api_key_description: string;
  use_proxy: boolean;
  provider_name: string;
  provider_key: string;
  upstream_model_name?: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
}

function getPreferredSource(editingData?: Partial<EditingProviderData> | null) {
  return (
    editingData?.upstream_sources?.find((source) => source.is_default) ??
    editingData?.upstream_sources?.find((source) => source.is_enabled) ??
    editingData?.upstream_sources?.[0]
  );
}

export function createProviderBootstrapFormState(
  editingData?: Partial<EditingProviderData> | null,
): ProviderBootstrapFormState {
  const source = getPreferredSource(editingData);
  return {
    ...createProviderSourceDraft(source),
    api_key: "",
    public_name: "",
    api_key_description: "",
    use_proxy: source?.use_proxy ?? false,
    provider_name: trimText(editingData?.name),
    provider_key: trimText(editingData?.provider_key),
    model_kind: "CHAT",
    billing_mode: "FREE",
  };
}

export function syncProviderBootstrapFormState(
  form: ProviderBootstrapFormState,
  editingData?: Partial<EditingProviderData> | null,
): ProviderBootstrapFormState {
  if (!editingData) {
    return form;
  }

  const source = getPreferredSource(editingData);
  Object.assign(form, createProviderSourceDraft(source));
  form.provider_name = trimText(editingData.name);
  form.provider_key = trimText(editingData.provider_key);

  return form;
}

function trimText(value: unknown): string {
  return typeof value === "string" ? value.trim() : "";
}

function titleize(value: unknown): string {
  const text = trimText(value);
  if (!text) return "";

  return text
    .replace(/[_-]+/g, " ")
    .replace(/\s+/g, " ")
    .toLowerCase()
    .replace(/\b\w/g, (char) => char.toUpperCase());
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
        source_selection_mode?: string;
        source_config?: ModelSourceConfigSummary;
        is_enabled?: boolean;
        direct_access_enabled?: boolean;
      }
    | null
    | undefined,
  sources: UpstreamSource[] = [],
): LocalEditableModelItem {
  return {
    id: model?.id ?? null,
    revision: model?.revision ?? 0,
    public_name: model?.public_name ?? "",
    upstream_model_name: model?.upstream_model_name ?? null,
    model_kind: model?.model_kind ?? "CHAT",
    billing_mode: model?.billing_mode ?? "FREE",
    source_config:
      model?.source_config ?? buildBootstrapSourceConfigSummary(model, sources),
    is_enabled: model?.is_enabled ?? true,
    is_direct_access_enabled: model?.direct_access_enabled ?? true,
    isEditing: false,
    checkStatus: "unchecked",
  };
}

export function buildBootstrapSourceConfigSummary(
  model:
    | Pick<
        {
          source_selection_mode?: string;
        },
        "source_selection_mode"
      >
    | null
    | undefined,
  sources: UpstreamSource[] = [],
): ModelSourceConfigSummary {
  const sourceSelectionMode =
    model?.source_selection_mode === "EXPLICIT" ? "EXPLICIT" : "INHERIT_ALL";
  const visibleSources = sources.filter((source) => source.deleted_at === null);

  return {
    source_selection_mode: sourceSelectionMode,
    bindings: [],
    declared_source_count:
      sourceSelectionMode === "INHERIT_ALL" ? visibleSources.length : 0,
    enabled_source_count:
      sourceSelectionMode === "INHERIT_ALL"
        ? visibleSources.filter((source) => source.is_enabled).length
        : 0,
    model_default_source_id: null,
    warnings:
      sourceSelectionMode === "INHERIT_ALL" && visibleSources.length === 0
        ? ["no_visible_source"]
        : sourceSelectionMode === "EXPLICIT"
          ? ["explicit_empty"]
          : [],
  };
}

export function mapProviderCredentialSummary(
  key: ProviderCredentialSummary | null | undefined,
): LocalProviderCredentialItem | null {
  if (!key) return null;
  return {
    id: key.id,
    provider_id: key.provider_id,
    description: key.description ?? null,
    key_prefix: key.key_prefix,
    key_last4: key.key_last4,
    is_enabled: key.is_enabled,
    created_at: key.created_at,
    updated_at: key.updated_at,
    checkStatus: "unchecked",
  };
}

export function createEmptyEditingProviderData(): EditingProviderData {
  return {
    id: null,
    revision: 0,
    name: "",
    provider_key: "",
    is_enabled: true,
    credential_selection_mode: "QUEUE",
    upstream_sources: [],
    models: [],
    provider_credentials: [],
  };
}

export function buildProviderBootstrapPayload(
  form: ProviderBootstrapFormState,
  saveAndTest = false,
): ProviderBootstrapPayload {
  const payload: ProviderBootstrapPayload = {
    initial_source: {
      ...buildSourceCreatePayload(form),
      is_enabled: true,
      is_default: true,
    },
    credential_secret: trimText(form.api_key),
    public_name: trimText(form.public_name),
    model_kind: form.model_kind,
    billing_mode: form.billing_mode,
    key: trimText(form.key ?? form.provider_key),
    save_and_test: !!saveAndTest,
  };

  const providerName = trimText(form.name ?? form.provider_name);
  if (providerName) {
    payload.name = providerName;
  }

  const upstreamModelName = trimText(form.upstream_model_name);
  if (upstreamModelName) {
    payload.upstream_model_name = upstreamModelName;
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
): ProviderUpdatePayload {
  return {
    expected_revision: editingData.revision,
    name: trimText(form.provider_name) || trimText(editingData.name),
    is_enabled: editingData.is_enabled,
    credential_selection_mode: editingData.credential_selection_mode,
  };
}

export function buildProviderBootstrapPreview(
  form: ProviderBootstrapPreviewState,
  response: ProviderBootstrapResponse | null = null,
): {
  provider_name: string;
  provider_key: string;
} {
  const providerName =
    trimText(response?.provider_name) ||
    trimText(response?.provider?.name) ||
    trimText(form.provider_name ?? form.name) ||
    titleize(form.profile_type) ||
    "Provider";

  const providerKey =
    trimText(response?.provider_key) ||
    trimText(response?.provider?.provider_key) ||
    trimText(form.provider_key ?? form.key);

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
  const source = getPreferredSource(editingData);
  const preview = buildProviderBootstrapPreview(
    {
      profile_type: source?.profile_type ?? "OPENAI",
      provider_name: editingData.name,
      provider_key: editingData.provider_key,
    },
    response,
  );

  if (provider?.id !== undefined && provider.id !== null) {
    editingData.id = provider.id;
  }
  if (provider) editingData.revision = provider.revision;

  editingData.name =
    trimText(provider?.name) || preview.provider_name || editingData.name;
  editingData.provider_key =
    trimText(provider?.provider_key) ||
    preview.provider_key ||
    editingData.provider_key;
  if (provider) {
    editingData.is_enabled = provider.is_enabled;
    editingData.credential_selection_mode = provider.credential_selection_mode;
    editingData.upstream_sources = provider.upstream_sources.map((source) => ({
      ...source,
      base_url: trimText(source.base_url),
    }));
  }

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
    const normalizedModel = mapCreatedModel(
      response.created_model,
      editingData.upstream_sources,
    );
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

export function normalizeBootstrapCheckResult(checkResult: unknown): {
  ok: boolean;
  message: string;
} | null {
  if (checkResult === null || checkResult === undefined) {
    return null;
  }

  if (typeof checkResult === "boolean") {
    return {
      ok: checkResult,
      message: "",
    };
  }

  if (typeof checkResult === "string") {
    return {
      ok: false,
      message: checkResult,
    };
  }

  if (Array.isArray(checkResult)) {
    return {
      ok: checkResult.length === 0,
      message: checkResult.join(", "),
    };
  }

  if (typeof checkResult === "object") {
    const record = checkResult as Record<string, unknown>;
    if (
      record.status === "success" ||
      record.status === "failed" ||
      record.status === "check_skipped"
    ) {
      return {
        ok: record.status !== "failed",
        message: trimText(record.message ?? ""),
      };
    }
    if ("ok" in record) {
      return {
        ok: !!record.ok,
        message: trimText(record.message ?? record.error ?? ""),
      };
    }

    if ("success" in record) {
      return {
        ok: !!record.success,
        message: trimText(record.message ?? record.error ?? ""),
      };
    }

    if ("error" in record && record.error) {
      return {
        ok: false,
        message: String(record.error),
      };
    }

    if ("message" in record && record.message) {
      return {
        ok: true,
        message: String(record.message),
      };
    }
  }

  return {
    ok: true,
    message: "",
  };
}
