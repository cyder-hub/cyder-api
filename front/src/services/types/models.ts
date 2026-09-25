import type { RequestPatchVariantAggregate } from "./requestPatch";
import type { ProviderSummaryItem } from "./providers";

export type AccountingMode =
  | "VALUATION_ONLY"
  | "WALLET_ONLY"
  | "COST_ONLY"
  | "WALLET_AND_COST";
// Presentation only: this is never submitted as model configuration.
export type WalletMode = "FREE" | "METERED";
export type ModelBillingReadiness =
  | "FREE"
  | "METERED_READY"
  | "RATE_CARD_NOT_READY"
  | "FX_NOT_READY";

export interface ModelChannelApiSummary {
  api_id: string;
  request_contract: string;
  supports_streaming: boolean;
}

export type ModelCapability =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS"
  | "CONVERSATION_IMAGE_OUTPUT"
  | "HOSTED_IMAGE_TOOL";

export type BillingScene =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS"
  | "HOSTED_IMAGE_TOOL";

export type ModelOperation =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS";

export interface ModelBillingProfile {
  id: number;
  version_id: number;
  revision: number;
  scene: BillingScene;
  accounting_mode: AccountingMode;
  rate_card_id: number | null;
}

export interface ModelChannelOperation {
  operation: ModelOperation;
  executable: boolean;
  failure: string | null;
}

export interface CapabilityModelView {
  id: number;
  version_id: number;
  provider_id: number;
  revision: number;
  public_name: string;
  upstream_model_name: string;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  capabilities: ModelCapability[];
  default_image_tool_model_id: number | null;
  billing_profiles: ModelBillingProfile[];
  channel_operations: ModelChannelOperation[];
}

export interface ModelSummaryItem extends CapabilityModelView {
  provider_key: string;
  provider_name: string;
  provider_enabled: boolean;
  provider_channel_type: ProviderSummaryItem["channel_type"];
}

export interface ModelDetailResponse extends CapabilityModelView {
  request_patch_variants: RequestPatchVariantAggregate[];
}

export type ModelItem = CapabilityModelView;

export interface CreateModelBillingProfilePayload {
  scene: BillingScene;
  accounting_mode: AccountingMode;
  rate_card_id: number | null;
}

export interface CreateModelPayload {
  provider_id: number;
  public_name: string;
  upstream_model_name: string;
  capabilities: ModelCapability[];
  default_image_tool_model_id: number | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  billing_profiles: CreateModelBillingProfilePayload[];
}

export interface UpdateModelPayload {
  expected_revision: number;
  public_name: string;
  upstream_model_name: string;
  capabilities: ModelCapability[];
  default_image_tool_model_id: number | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}
