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

export function formatCheckChannelEvidence(_result: ProviderCheckResponse, labels: { channel: string; api: string; credential: string }): string {
  return `${labels.channel} · ${labels.api} · ${labels.credential}`;
}

export function buildEnabledModelOptions(
  models: LocalEditableModelItem[],
  getLabel: (model: LocalEditableModelItem, index: number) => string,
): CheckOption[] {
  return models
    .map((model, index) => ({ model, index }))
    .filter(
      ({ model }) =>
        model.id !== null && model.capabilities.includes("CONVERSATION") && model.is_enabled,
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
