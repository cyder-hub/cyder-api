import type {
  ProviderCredentialSummary,
  ProviderBootstrapPayload,
  ProviderBootstrapResponse,
  ProviderCheckResponse,
  ProviderUpdatePayload,
  ChannelDefinition,
  ChannelType,
  ProviderBase,
} from "@/services/types";
import type {
  EditingProviderData,
  LocalProviderCredentialItem,
} from "../types";
import {
  buildChannelConfig,
  cloneChannelConfigDraft,
  createChannelConfigDraft,
  switchChannelConfigDraft,
  type ChannelConfigDraft,
} from "./channelContract.ts";

export interface ProviderBootstrapPreviewState {
  provider_name?: string;
  provider_key?: string;
}

export interface ProviderBootstrapFormState
  extends ProviderBootstrapPreviewState,
    ChannelConfigDraft {
  api_key_description: string;
  provider_name: string;
  provider_key: string;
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

export function isProviderCredentialRevisionConflict(error: unknown): boolean {
  const response = (error as { response?: { status?: number; data?: { code?: unknown; symbol?: unknown } } } | null)?.response;
  return response?.status === 409 && response.data?.code === 1216
    && response.data.symbol === "PROVIDER_CREDENTIAL_REVISION_CONFLICT";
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

export interface ProviderCommitReceipt {
  resource_kind: "provider" | "provider_credential";
  resource_id: number;
  revision: number | null;
}

export function providerCommittedReceipt(error: unknown): ProviderCommitReceipt | null {
  if (typeof error !== "object" || error === null || !("response" in error)) return null;
  const response = (error as { response?: { status?: number; data?: {
    code?: unknown; symbol?: unknown; committed?: unknown;
    resource?: { type?: unknown; receipt?: Partial<ProviderCommitReceipt> };
  } } }).response;
  const data = response?.data;
  const receipt = data?.resource?.receipt;
  if (response?.status !== 503 || data?.code !== 1202 || data.symbol !== "RUNTIME_SYNC_FAILED" ||
      data.committed !== true || data.resource?.type !== "PROVIDER" || !receipt ||
      (receipt.resource_kind !== "provider" && receipt.resource_kind !== "provider_credential") ||
      !Number.isSafeInteger(receipt.resource_id) || (receipt.resource_id ?? 0) <= 0 ||
      (receipt.revision !== null && (!Number.isSafeInteger(receipt.revision) || (receipt.revision ?? -1) < 0))) return null;
  return { resource_kind: receipt.resource_kind, resource_id: receipt.resource_id!, revision: receipt.revision! };
}

export function createProviderBootstrapFormState(
  definition: ChannelDefinition,
  editingData?: Partial<EditingProviderData> | null,
): ProviderBootstrapFormState {
  return {
    ...createChannelConfigDraft(definition, editingData?.channel_config),
    api_key_description: "",
    provider_name: trimText(editingData?.name),
    provider_key: trimText(editingData?.provider_key),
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

export interface ProviderChannelPreviewState {
  token: number;
  fingerprint: string | null;
}

export interface ProviderChannelDraftSession {
  drafts: Map<ChannelType, ChannelConfigDraft>;
  preview: ProviderChannelPreviewState;
}

export function createProviderChannelDraftSession(): ProviderChannelDraftSession {
  return { drafts: new Map(), preview: { token: 0, fingerprint: null } };
}

export function activateProviderChannelDraft(
  session: ProviderChannelDraftSession,
  definition: ChannelDefinition,
  current: ChannelConfigDraft,
  sourceDefinition?: ChannelDefinition,
  baselineDraft?: ChannelConfigDraft,
): ChannelConfigDraft {
  if (current.channel_type !== definition.channel_type) {
    const previous = cloneChannelConfigDraft(current);
    if (previous.channel_type === "OPENCODE_GO") previous.options.fixed_session_id = "";
    session.drafts.set(current.channel_type, previous);
  }
  if (current.channel_type === definition.channel_type) return cloneChannelConfigDraft(current);
  const remembered = session.drafts.get(definition.channel_type);
  if (remembered) return cloneChannelConfigDraft(remembered);
  if (baselineDraft?.channel_type === definition.channel_type) {
    return cloneChannelConfigDraft(baselineDraft);
  }
  return switchChannelConfigDraft(current, definition, sourceDefinition);
}

export function invalidateProviderChannelPreview(
  session: ProviderChannelDraftSession,
): void {
  session.preview.token += 1;
  session.preview.fingerprint = null;
}

export function clearProviderChannelDraftSession(
  session: ProviderChannelDraftSession,
): void {
  session.drafts.clear();
  invalidateProviderChannelPreview(session);
}

export function beginProviderChannelPreview(
  session: ProviderChannelDraftSession,
): number {
  session.preview.token += 1;
  session.preview.fingerprint = null;
  return session.preview.token;
}

export function providerChannelPreviewTokenIsCurrent(
  session: ProviderChannelDraftSession,
  token: number,
): boolean {
  return session.preview.token === token;
}

export function commitProviderChannelPreview(
  session: ProviderChannelDraftSession,
  token: number,
  fingerprint: string,
): boolean {
  if (!providerChannelPreviewTokenIsCurrent(session, token)) return false;
  session.preview.fingerprint = fingerprint;
  return true;
}

export function providerChannelPreviewIsCurrent(
  session: ProviderChannelDraftSession,
  fingerprint: string,
): boolean {
  return (
    session.preview.fingerprint !== null &&
    session.preview.fingerprint === fingerprint
  );
}

export function rebaseEditingProviderDataFromProvider(
  editingData: EditingProviderData,
  provider: ProviderBase,
): EditingProviderData {
  editingData.id = provider.id;
  editingData.revision = provider.revision;
  editingData.name = trimText(provider.name) || editingData.name;
  editingData.provider_key =
    trimText(provider.provider_key) || editingData.provider_key;
  editingData.is_enabled = provider.is_enabled;
  editingData.credential_selection_mode = provider.credential_selection_mode;
  editingData.channel_type = provider.channel_type;
  editingData.config_structure_version = provider.config_structure_version;
  editingData.channel_config = provider.channel_config;
  return editingData;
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
    key_mask: key.key_mask,
    revision: key.revision,
    is_enabled: key.is_enabled,
    created_at: key.created_at,
    updated_at: key.updated_at,
    checkStatus: "unchecked",
  };
}

/** Updating a row cannot resurrect one removed while the request was pending. */
export function applyProviderCredentialSummary(
  editingData: EditingProviderData,
  summary: ProviderCredentialSummary,
  allowInsert = false,
): boolean {
  if (summary.provider_id !== editingData.id) return false;
  const index = editingData.provider_credentials.findIndex((key) => key.id === summary.id);
  const previous = editingData.provider_credentials[index];
  if (index < 0 && !allowInsert || previous && previous.revision > summary.revision) return false;
  const next = mapProviderCredentialSummary(summary)!;
  if (previous) {
    next.checkStatus = previous.checkStatus;
    next.checkMessage = previous.checkMessage;
    editingData.provider_credentials.splice(index, 1, next);
  } else editingData.provider_credentials.push(next);
  return true;
}

export function createProviderCredentialRequestScope(providerId: () => number | null, accountGeneration: () => number) {
  let epoch = 0;
  return {
    invalidate: () => { epoch++; },
    capture: () => {
      const started = epoch, owner = providerId(), generation = accountGeneration();
      return () => started === epoch && owner === providerId() && generation === accountGeneration();
    },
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
    perform_check: !!saveAndTest,
  };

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
): ProviderUpdatePayload {
  const payload: ProviderUpdatePayload = {
    expected_revision: editingData.revision,
    name: trimText(form.provider_name) || trimText(editingData.name),
    is_enabled: editingData.is_enabled,
    credential_selection_mode: editingData.credential_selection_mode,
    channel_type: definition.channel_type,
    channel_config: buildChannelConfig(form, definition),
  };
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
