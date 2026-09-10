export type PricingAdjustmentPhase = "FUTURE" | "CURRENT" | "HISTORICAL" | "STOPPED";

export interface PricingAdjustmentDetail {
  id: number;
  model_id: number;
  model_public_name: string | null;
  name: string;
  description: string | null;
  factor_ppm: number;
  starts_at: number;
  ends_at: number;
  stopped_at: number | null;
  created_at: number;
  phase: PricingAdjustmentPhase;
  can_stop: boolean;
  can_delete: boolean;
}

export interface PricingAdjustmentListQuery {
  model_id?: number;
  phase?: PricingAdjustmentPhase;
  active_at?: number;
  page?: number;
  page_size?: number;
}

export interface PricingAdjustmentListPage {
  page: number;
  page_size: number;
  total: number;
  items: PricingAdjustmentDetail[];
}

export interface CreatePricingAdjustmentPayload {
  model_id: number;
  name: string;
  description: string | null;
  factor_ppm: number;
  starts_at: number;
  ends_at: number;
}

export interface StopPricingAdjustmentPayload {
  stopped_at: number;
}
