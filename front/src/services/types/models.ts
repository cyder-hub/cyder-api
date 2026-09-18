import type { RequestPatchVariantAggregate } from "./requestPatch";
import type { ModelRateCardSummary } from "./rateCards";
import type {
  ChannelApiId,
  ChannelRequestOperation,
  ChannelType,
} from "./providers";

export type ModelKind = "CHAT" | "EMBEDDING" | "RERANK";
export type BillingMode = "FREE" | "METERED";
export type ModelBillingReadiness =
  | "FREE"
  | "METERED_READY"
  | "RATE_CARD_NOT_READY"
  | "FX_NOT_READY";

export interface ModelChannelApiSummary {
  api_id: ChannelApiId;
  request_contract: string;
  supports_streaming: boolean;
}

export interface ModelChannelSummary {
  provider_id: number;
  channel_type: ChannelType;
  provider_enabled: boolean;
  model_enabled: boolean;
  direct_access_enabled: boolean;
  model_kind: ModelKind;
  operation: ChannelRequestOperation;
  executable: boolean;
  failure: string | null;
  candidate_apis: ModelChannelApiSummary[];
}

export interface ModelDetailModel {
  id: number;
  provider_id: number;
  current_version_id: number;
  revision: number;
  public_name: string;
  upstream_model_name: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  deleted_at: number | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  created_at: number;
  updated_at: number;
}

export interface ModelItem extends ModelDetailModel {
  channel: ModelChannelSummary;
  rate_card: ModelRateCardSummary | null;
  billing_readiness: ModelBillingReadiness;
}

export interface ModelSummaryItem {
  id: number;
  provider_id: number;
  current_version_id: number;
  revision: number;
  provider_key: string;
  provider_name: string;
  public_name: string;
  upstream_model_name: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  channel: ModelChannelSummary;
  rate_card: ModelRateCardSummary | null;
  billing_readiness: ModelBillingReadiness;
}

export interface ModelDetailResponse {
  model: ModelDetailModel;
  request_patch_variants: RequestPatchVariantAggregate[];
  channel: ModelChannelSummary;
  rate_card: ModelRateCardSummary | null;
  billing_readiness: ModelBillingReadiness;
}

export interface CreateModelPayload {
  provider_id: number;
  public_name: string;
  upstream_model_name?: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  is_enabled: boolean;
}

export interface UpdateModelPayload {
  expected_revision: number;
  public_name: string;
  upstream_model_name: string;
  billing_mode: BillingMode;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}
