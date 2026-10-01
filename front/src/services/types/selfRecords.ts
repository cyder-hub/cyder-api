import type { SensitiveContentSummaryV1 } from "./sensitiveContentSummary";
/** Self-only retained request evidence. These are not Manager record DTOs. */
export interface SelfRecordUsage {
  completeness: string | null;
  known_input_tokens: number | null;
  known_cache_read_input_tokens: number | null;
  known_output_tokens: number | null;
  known_input_images: number | null;
  known_output_images: number | null;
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
  requested_model_name: string;
  model_id: number | null;
  physical_model_name: string | null;
  logical_model_id: number | null;
  logical_model_name: string | null;
  operation: string;
  downstream_protocol: string;
  request_source: "STANDARD" | "ADMIN_DIAGNOSTIC";
  status: "SUCCESS" | "ERROR" | "CANCELLED";
  error: { category: string; description: string } | null;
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
    quantity: number | null;
  }>;
  valuation_lines: Array<{
    component_ordinal: number;
    currency: string;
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
