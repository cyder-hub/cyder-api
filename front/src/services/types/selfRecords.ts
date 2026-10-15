import type { SensitiveContentSummaryV1 } from "./sensitiveContentSummary";
import type { SelfRecordError } from "./selfErrors";
import type { BillingScene } from "./models";
/** Self-only retained request evidence. These are not Manager record DTOs. */
export interface SelfRecordUsage {
  completeness: string | null;
  known_input_tokens: string | null;
  known_cache_read_input_tokens: string | null;
  known_output_tokens: string | null;
  known_input_images: string | null;
  known_output_images: string | null;
  unknown_quantity_count: number | null;
}

export interface SelfRecordConsumption {
  state: "DEBITED" | "ZERO" | "NOT_CHARGED" | "UNSETTLED" | "UNKNOWN";
  settlement_status: string | null;
  currency: string | null;
  amount: string | null;
}

export interface SelfRecordSummary {
  request_id: string;
  received_at: number;
  key_name: string;
  key_mask: string;
  requested_model_name: string;
  model_id: number | null;
  physical_model_name: string | null;
  logical_model_id: number | null;
  logical_model_name: string | null;
  operation: string;
  downstream_protocol: string;
  request_source: "STANDARD" | "ADMIN_DIAGNOSTIC";
  status: "SUCCESS" | "ERROR" | "CANCELLED";
  error: SelfRecordError | null;
  total_duration_ms: number;
  first_token_after_ms: number | null;
  usage: SelfRecordUsage;
  consumption: SelfRecordConsumption;
}

export interface SelfRecordPage {
  items: SelfRecordSummary[];
  total: number;
  next_cursor: string | null;
  snapshot_at: number;
}

export interface SelfRecordOption {
  kind: "PHYSICAL" | "LOGICAL";
  id: number;
  name: string;
  provider_name: string | null;
}

export interface SelfRecordOptions {
  items: SelfRecordOption[];
  total: number;
  limit: number;
  offset: number;
}

export interface SelfRecordDetail {
  sensitive_content: SensitiveContentSummaryV1 | null;
  summary: SelfRecordSummary;
  usage_quantities: Array<{
    component_ordinal: number;
    measure: string;
    direction: string;
    modality: string;
    cache_kind: string;
    purpose: string;
    availability: string;
    quantity: string | null;
  }>;
  wallet_pricing_components: SelfWalletPricingComponent[];
}

export interface SelfWalletPricingComponent {
  component_ordinal: number;
  scene: BillingScene;
  currency: string | null;
  subtotal_before_adjustment: string | null;
  subtotal_after_adjustment: string | null;
  adjustment_factor_ppm: number | null;
  explanation_state: "COMPLETE" | "PARTIAL" | "UNKNOWN";
  explanation_reason: "EVIDENCE_INCONSISTENT" | "PRICE_EVIDENCE_UNAVAILABLE" | "PRICE_EVIDENCE_PARTIAL" | "SETTLEMENT_EVIDENCE_PARTIAL" | "FX_EVIDENCE_UNAVAILABLE" | null;
  settlement: {
    status: string | null;
    source_currency: string | null;
    source_amount: string | null;
    wallet_currency: string | null;
    converted_amount: string | null;
    fx_numerator: string | null;
    fx_denominator: string | null;
  } | null;
  lines: Array<{
    selector_kind: string;
    measure: string | null;
    direction: string | null;
    modality: string | null;
    cache_kind: string | null;
    purpose: string | null;
    quantity: number;
    pricing_quantity: number;
    unit_amount: string;
    amount: string;
  }>;
}
