import type {
  BillingMode,
  ModelBillingReadiness,
  ModelChannelSummary,
  ModelKind,
  ModelRateCardSummary,
} from "@/services/types";

export interface EditingModelData {
  id: number;
  revision: number;
  provider_id: number;
  public_name: string;
  upstream_model_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  billing_readiness?: ModelBillingReadiness;
  rate_card?: ModelRateCardSummary | null;
  is_enabled: boolean;
  direct_access_enabled: boolean;
  channel?: ModelChannelSummary;
}
