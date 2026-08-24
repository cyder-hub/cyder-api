export type PromotionScope = "PROVIDER" | "MODEL";
export type PromotionPhase = "FUTURE" | "CURRENT" | "HISTORICAL" | "CANCELLED";
export type PromotionMultiplier = string;

export type PromotionTarget =
  | { scope: "PROVIDER"; provider_id: number }
  | { scope: "MODEL"; model_id: number };

export type PromotionTargetSummary =
  | {
      scope: "PROVIDER";
      provider_id: number;
      target_exists: boolean;
      provider_key: string | null;
      provider_name: string | null;
    }
  | {
      scope: "MODEL";
      model_id: number;
      target_exists: boolean;
      model_name: string | null;
      provider_id: number | null;
      provider_key: string | null;
      provider_name: string | null;
    };

export interface PromotionCapabilities {
  can_update: boolean;
  can_cancel: boolean;
  can_terminate: boolean;
}

export interface PromotionSnapshot {
  id: number;
  revision: number;
  target: PromotionTarget;
  multiplier: PromotionMultiplier;
  starts_at: number;
  ends_at: number | null;
  cancelled_at: number | null;
  terminated_at: number | null;
}

export interface PromotionDetail extends PromotionSnapshot {
  name: string;
  description: string | null;
  created_at: number;
  updated_at: number;
  phase_evaluated_at: number;
  phase: PromotionPhase;
  capabilities: PromotionCapabilities;
  target_summary: PromotionTargetSummary;
}

export interface PromotionListPage {
  page: number;
  page_size: number;
  total: number;
  items: PromotionDetail[];
}

export interface PromotionListQuery {
  scope?: PromotionScope;
  target_id?: number;
  phase?: PromotionPhase;
  active_at?: number;
  page?: number;
  page_size?: number;
}

export interface CreatePromotionPayload {
  name: string;
  description?: string | null;
  target: PromotionTarget;
  multiplier: PromotionMultiplier;
  starts_at?: number | null;
  ends_at?: number | null;
}

export interface UpdatePromotionPayload {
  expected_revision: number;
  name: string;
  description?: string | null;
  multiplier: PromotionMultiplier;
  starts_at: number;
  ends_at?: number | null;
}

export interface PromotionRevisionPayload {
  expected_revision: number;
}

export interface EffectivePromotionQuery {
  provider_id: number;
  model_id: number;
  pricing_at: number;
}

export type PromotionWinnerScope = PromotionScope | null;
export type PromotionOverrideReason =
  | "NO_EFFECTIVE_PROMOTION"
  | "PROVIDER_ONLY"
  | "MODEL_ONLY"
  | "MODEL_OVERRIDES_PROVIDER";

export interface EffectivePromotion {
  provider_id: number;
  model_id: number;
  pricing_at: number;
  provider_candidate: PromotionSnapshot | null;
  model_candidate: PromotionSnapshot | null;
  winner_scope: PromotionWinnerScope;
  winner: PromotionSnapshot | null;
  override_reason: PromotionOverrideReason;
}
