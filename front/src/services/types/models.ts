import type { RequestPatchVariantAggregate } from "./requestPatch";
import type { ModelRateCardSummary } from "./rateCards";
import type { LogicalPublicNameImpact } from "./publicNames";

export type ModelSourceSelectionMode = "INHERIT_ALL" | "EXPLICIT";
export type ModelKind = "CHAT" | "EMBEDDING" | "RERANK";
export type BillingMode = "FREE" | "METERED";
export type ModelBillingReadiness =
  | "FREE"
  | "METERED_READY"
  | "RATE_CARD_NOT_READY"
  | "FX_NOT_READY";

export interface ModelSourceBindingPayload {
  source_id: number;
  is_default: boolean;
}

export interface ModelSourceConfigPayload {
  source_selection_mode: ModelSourceSelectionMode;
  bindings: ModelSourceBindingPayload[];
}

export interface ModelSourceConfigMutationPreview {
  source_config: ModelSourceConfigPayload;
  public_name_impact: LogicalPublicNameImpact;
  state_fingerprint: string;
}

export interface ModelSourceConfigApplyPayload {
  source_config: ModelSourceConfigPayload;
  contract_version: 1;
  state_fingerprint: string;
}

export interface ModelSourceBindingSummary extends ModelSourceBindingPayload {
  profile_type: string;
  is_enabled: boolean;
}

export interface ModelSourceConfigSummary {
  source_selection_mode: ModelSourceSelectionMode | string;
  bindings: ModelSourceBindingSummary[];
  declared_source_count: number;
  enabled_source_count: number;
  model_default_source_id: number | null;
  warnings: string[];
}

export interface SourceSelectionTraceEntry {
  key: string;
  source_ids: number[];
}

export interface ModelSourceProtocolExplain {
  downstream_protocol: string;
  selection_status: string;
  source_id: number | null;
  profile_type: string | null;
  upstream_protocol: string | null;
  selection_reason: string | null;
  transform_required: boolean | null;
  decision_trace: SourceSelectionTraceEntry[];
  failure_reason: string | null;
  generation_execution_status: string;
  generation_execution_reason: string;
}

export interface ModelSourceExplain {
  model_id: number;
  provider_id: number;
  source_selection_mode: ModelSourceSelectionMode | string;
  provider_enabled: boolean;
  model_enabled: boolean;
  declared_source_count: number;
  enabled_source_count: number;
  model_default_source_id: number | null;
  warnings: string[];
  protocols: ModelSourceProtocolExplain[];
}

export interface ModelItem {
  id: number;
  revision: number;
  current_version_id: number;
  public_name: string;
  upstream_model_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  billing_readiness: ModelBillingReadiness;
  source_selection_mode: ModelSourceSelectionMode | string;
  source_config: ModelSourceConfigSummary;
  rate_card: ModelRateCardSummary | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}

export interface ModelDetail {
  model: ModelDetailModel;
  request_patch_variants: RequestPatchVariantAggregate[];
  source_config: ModelSourceConfigSummary;
  rate_card: ModelRateCardSummary | null;
  billing_readiness: ModelBillingReadiness;
}

export interface ModelSummaryItem {
  id: number;
  provider_id: number;
  provider_key: string;
  provider_name: string;
  revision: number;
  current_version_id: number;
  public_name: string;
  upstream_model_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  billing_readiness: ModelBillingReadiness;
  source_selection_mode: ModelSourceSelectionMode | string;
  source_config: ModelSourceConfigSummary;
  rate_card: ModelRateCardSummary | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}

export interface ModelDetailModel {
  id: number;
  provider_id: number;
  revision: number;
  current_version_id: number;
  public_name: string;
  upstream_model_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  source_selection_mode: ModelSourceSelectionMode | string;
  deleted_at: number | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  created_at: number;
  updated_at: number;
}

export interface ModelDetailResponse {
  model: ModelDetailModel;
  request_patch_variants: RequestPatchVariantAggregate[];
  source_config: ModelSourceConfigSummary;
  rate_card: ModelRateCardSummary | null;
  billing_readiness: ModelBillingReadiness;
}

// ========== Model CRUD Payloads ==========
export interface CreateModelPayload {
  provider_id: number;
  public_name: string;
  upstream_model_name?: string | null;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  is_enabled: boolean;
  source_config?: ModelSourceConfigPayload;
}

export interface UpdateModelPayload {
  expected_revision: number;
  public_name: string;
  upstream_model_name: string;
  billing_mode: BillingMode;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}
