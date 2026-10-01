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

export type ModelBatchRequest =
  | { kind: "MODEL_STATE"; targets: { model_id: number; expected_revision: number }[]; patch: { is_enabled?: boolean; direct_access_enabled?: boolean } }
  | { kind: "ACCOUNTING"; targets: { model_id: number; expected_revision: number; expected_profile_revision: number }[]; scene: BillingScene; patch: { wallet_debit_enabled?: boolean; cost_included?: boolean } };
export type ModelBatchStatus = "READY" | "APPLIED" | "NOOP" | "FAILED" | "COMMITTED_SYNC_FAILED";
export type ModelBatchReason = "MODEL_NOT_FOUND" | "MODEL_REVISION_CONFLICT" | "PROFILE_REVISION_CONFLICT" | "SCENE_UNSUPPORTED" | "PROFILE_MISSING" | "WALLET_REQUIRES_RATE_CARD" | "INVALID_CONFIGURATION" | "PERSISTENCE" | "RUNTIME_SYNC" | "UNAVAILABLE";
export interface ModelBatchValues {
  model_revision: number;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  profile: Omit<ModelBillingProfile, "version_id"> | null;
}
export interface ModelBatchResult {
  model_id: number;
  public_name: string | null;
  provider_id: number | null;
  status: ModelBatchStatus;
  reason: ModelBatchReason | null;
  before: ModelBatchValues | null;
  after: ModelBatchValues | null;
}
export interface ModelBatchResponse { results: ModelBatchResult[] }
