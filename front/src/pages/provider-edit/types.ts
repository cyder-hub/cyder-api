import type {
  BillingMode,
  ChannelConfig,
  ChannelCredentialForm,
  ChannelType,
  ModelBillingReadiness,
  ModelChannelSummary,
  ModelKind,
  ProviderBalanceQueryConfig,
} from "@/services/types";

export interface LocalProviderCredentialItem {
  id: number;
  provider_id: number;
  credential_form: ChannelCredentialForm;
  description: string | null;
  key_prefix: string;
  key_last4: string;
  is_enabled: boolean;
  created_at: number;
  updated_at: number;
  checkStatus: "unchecked" | "checking" | "success" | "error";
  checkMessage?: string;
}

export interface LocalEditableModelItem {
  id: number | null;
  revision: number;
  public_name: string;
  upstream_model_name: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  persisted_billing_mode?: BillingMode;
  billing_readiness?: ModelBillingReadiness;
  channel?: ModelChannelSummary;
  is_enabled: boolean;
  is_direct_access_enabled: boolean;
  isEditing: boolean;
  checkStatus: "unchecked" | "checking" | "success" | "error";
  checkMessage?: string;
}

export interface EditingProviderData {
  id: number | null;
  revision: number;
  name: string;
  provider_key: string;
  is_enabled: boolean;
  credential_selection_mode: "QUEUE" | "RANDOM";
  channel_type: ChannelType;
  config_structure_version: number;
  channel_config: ChannelConfig;
  balance_query_config: ProviderBalanceQueryConfig | null;
  models: LocalEditableModelItem[];
  provider_credentials: LocalProviderCredentialItem[];
}
