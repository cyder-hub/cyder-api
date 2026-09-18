import type {
  ChannelCredentialForm,
  ProviderCheckResponse,
} from "@/services/types";
import type {
  LocalEditableModelItem,
  LocalProviderCredentialItem,
} from "../types";

export type CheckDialogKind = "model" | "apiKey";

export interface CheckOption {
  value: number;
  label: string;
}

export function formatCheckChannelEvidence(result: ProviderCheckResponse): string {
  const credential =
    result.provider_credential_id === null
      ? "draft"
      : `credential #${result.provider_credential_id}`;
  return `${result.channel_api.channel_type} · ${result.channel_api.api_id} · ${credential}`;
}

export function buildEnabledModelOptions(
  models: LocalEditableModelItem[],
  getLabel: (model: LocalEditableModelItem, index: number) => string,
): CheckOption[] {
  return models
    .map((model, index) => ({ model, index }))
    .filter(
      ({ model }) =>
        model.id !== null && model.model_kind === "CHAT" && model.is_enabled,
    )
    .map(({ model, index }, optionIndex) => ({
      value: index,
      label: `#${optionIndex + 1} ${getLabel(model, index)}`,
    }));
}

export function buildEnabledApiKeyOptions(
  keys: LocalProviderCredentialItem[],
  expectedForm: ChannelCredentialForm,
  getLabel: (key: LocalProviderCredentialItem, index: number) => string,
): CheckOption[] {
  return keys
    .map((key, index) => ({ key, index }))
    .filter(
      ({ key }) => key.is_enabled && key.credential_form === expectedForm,
    )
    .map(({ key, index }, optionIndex) => ({
      value: index,
      label: `#${optionIndex + 1} ${getLabel(key, index)}`,
    }));
}
