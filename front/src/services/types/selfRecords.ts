import type { SavedUsage, SavedImage, SavedRequestCharge, SavedPricingIssue, PricingStatus, WalletSettlementStatus } from "./recordBilling";
import type { SensitiveContentSummary } from "./sensitiveContentSummary";
import type { SelfRecordError } from "./selfErrors";
/** Self-only retained request evidence. These are not Manager record DTOs. */
export interface SelfRecordUsage {
  status: "FINAL_COMPLETE" | "FINAL_PARTIAL" | "NON_FINAL" | null;
  known_token_lower_bound: string | null;
  primary_output_tokens: string | null;
  known_input_tokens: string | null;
  known_cache_read_input_tokens: string | null;
  known_output_tokens: string | null;
  known_input_images: string | null;
  known_output_images: string | null;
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
  requested_model_name: string | null;
  provider_name: string | null;
  model_id: string | null;
  physical_model_name: string | null;
  logical_model_id: string | null;
  logical_model_name: string | null;
  operation: string;
  downstream_protocol: string;
  request_source: "STANDARD" | "ADMIN_DIAGNOSTIC";
  status: "SUCCESS" | "ERROR" | "CANCELLED";
  error: SelfRecordError | null;
  total_duration_ms: number;
  first_token_after_ms: number | null;
  upstream_request_sent_after_ms: number | null;
  actual_response_mode: "NOT_FORMED" | "NON_STREAMING" | "STREAMING";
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
  id: string;
  name: string;
  provider_id: string | null;
  provider_name: string | null;
}

export interface SelfRecordOptions {
  current_items: SelfRecordOption[];
  items: SelfRecordOption[];
  total: number;
  limit: number;
  offset: number;
}

export interface SelfRecordDetail {
  sensitive_content: SensitiveContentSummary | null;
  summary: SelfRecordSummary;
  billing: SelfBilling;
}
export interface SelfBillingOwner {
  usage: SavedUsage[];
  images: SavedImage[];
  pricing: SelfWalletPricing | null;
}
export interface SelfBilling extends SelfBillingOwner {
  request_charge: SavedRequestCharge | null;
  tools: (SelfBillingOwner & { tool_ordinal: number; tool_kind: string; model_name: string | null })[];
}
export interface SelfWalletPricing {
  status: PricingStatus;
  currency: string | null;
  subtotal_before_picos: string | null;
  subtotal_after_picos: string;
  usd_amount_picos: string;
  adjustment_factor_permille: number | null;
  issues: SavedPricingIssue[];
  wallet_settlement_status: WalletSettlementStatus;
  wallet_currency: string | null;
  wallet_amount_picos: string;
  fx: { numerator: string; denominator: string } | null;
}
