import type { ApiRequestContractId } from "./requestPatch";
/** Saved format-22 billing bodies. All quantities, money and fact identities are exact strings. */
export type PricingStatus = "RATED" | "PARTIALLY_RATED" | "UNRATED" | "RATING_FAILED" | "NOT_BILLABLE";
export type WalletSettlementStatus = "NOT_REQUIRED" | "SETTLED" | "PARTIALLY_SETTLED" | "UNSETTLED";
export type SavedUsageSource = "PROVIDER_REPORTED" | "GATEWAY_OBSERVED" | "CONTRACT_GUARANTEED" | "CALCULATED_RESIDUAL";
export type SavedUsageUnknownReason = "NOT_OBSERVED" | "MISSING_PARTITION_MEMBER" | "CONFLICTING_OBSERVATION" | "ARITHMETIC_OVERFLOW" | "SNAPSHOT_REGRESSION" | "TERMINAL_NOT_OBSERVED";
export type SavedImageSource = "PROVIDER_RESPONSE" | "STREAM_EVENT" | "GATEWAY_DECODED";
export type SavedImageSpecSource = "PROVIDER_REPORTED" | "DECODED_HEADER" | "CONTRACT_GUARANTEED" | "REQUEST_DECLARED";
export type SavedFxUse = "TOOL_TO_PRICING" | "PRIMARY_TO_WALLET" | "TOOL_TO_WALLET" | "PRICING_TO_USD" | "WALLET_TO_USD";
export type SavedProducerProfile = "OPEN_AI_CONVERSATION" | "OPEN_AI_CONVERSATION_IMAGES" | "RESPONSES_CONVERSATION" | "ANTHROPIC_CONVERSATION" | "GEMINI_CONVERSATION" | "OPEN_AI_IMAGES" | "OPEN_AI_COMPATIBLE_IMAGES" | "GEMINI_IMAGES_BRIDGE" | "HOSTED_IMAGE_TOOL" | "EMBEDDING" | "RERANK" | "COUNT_TOKENS";
export interface SavedUsageDimension {
  measure: "TOKEN" | "IMAGE";
  direction: "INPUT" | "OUTPUT" | "TOTAL";
  modality: "TEXT" | "IMAGE" | "ALL";
  cache_kind: "NOT_APPLICABLE" | "UNCACHED" | "READ" | "WRITE" | "AGGREGATE";
  purpose: "STANDARD" | "REASONING" | "REFERENCE_IMAGE" | "MASK_IMAGE" | "FINAL_IMAGE" | "PROVIDER_TOTAL";
}
export type PricingIssueCode = "COMPONENT_MISMATCH" | "MISSING_BINDING" | "MISSING_PRICE" | "UNKNOWN_SPEC" | "UNMATCHED_SPEC" | "TIER_BASIS_UNKNOWN" | "IMAGE_QUANTITY_CONFLICT" | "USAGE_CONFLICT" | "OVERFLOW";
export interface SavedPricingIssue {
  code: PricingIssueCode;
  selector?: SavedUsageDimension;
  at_dispatch?: { input_total_tokens?: string; image_spec?: SavedImageSpec };
}
export interface SavedPrice { unit_amount_picos: string; amount_picos: string }
export interface SavedUsage extends SavedUsageDimension {
  accounting_role?: "CHARGEABLE" | "DETAIL";
  quantity?: string;
  source?: SavedUsageSource;
  unknown_reason?: SavedUsageUnknownReason;
  price?: SavedPrice;
  issues?: SavedPricingIssue[];
}
export interface SavedImageSpec {
  dimensions?: { width: number; height: number; source: SavedImageSpecSource };
  resolution?: { value: string; source: SavedImageSpecSource };
  quality?: { value: string; source: SavedImageSpecSource };
}
export interface SavedImage {
  result_id: string;
  result_class: "PREVIEW" | "FINAL" | "THOUGHT";
  source: SavedImageSource;
  downstream_materialized: boolean;
  spec?: SavedImageSpec;
  price?: SavedPrice;
  issues?: SavedPricingIssue[];
}
export interface SavedRequestCharge extends SavedPrice { issues?: SavedPricingIssue[] }
export interface SavedOwnerBilling {
  billing_profile_version_id?: string;
  rate_card_version_id?: string;
  schedule?: { schedule_version_id: string; matched: boolean };
  pricing_adjustment_id?: string;
  adjustment_factor_ppm?: number;
  usage?: SavedUsage[];
  images?: SavedImage[];
  issues?: SavedPricingIssue[];
}
export interface SavedToolBilling extends SavedOwnerBilling {
  source_currency_code?: "USD" | "CNY";
  wallet_amount_picos?: string;
}
export interface RequestBilling extends SavedOwnerBilling {
  pricing_at?: number;
  request_charge?: SavedRequestCharge;
  tool?: SavedToolBilling;
  fx?: { fx_rate_fact_id: string; uses: SavedFxUse[]; issues?: { use: SavedFxUse; code: "OVERFLOW" }[] }[];
}
export interface SavedPriceAmounts {
  subtotal_before_picos: string | null;
  subtotal_after_picos: string | null;
}
export interface SavedPatchRule { version_id: string; rule_ordinal: number }
export interface RequestTerminalDetail {
  terminal_stage: "ADMISSION" | "PARSE" | "PRE_DISPATCH" | "UPSTREAM" | "TRANSFORM" | "DOWNSTREAM_DELIVERY";
  client_ip?: string;
  downstream_http_status?: number;
  error_http_status?: number;
  timeout_phase?: "connect" | "request_send" | "first_byte" | "response_idle" | "total";
  retry_after_seconds?: number;
  downstream_url?: string;
  error_summary?: string;
  error_summary_original_bytes?: string;
  upstream_request_sent_at?: number;
  upstream_response_headers_after_ms?: number;
  upstream_first_body_chunk_after_ms?: number;
  max_upstream_response_idle_ms?: number;
  request_contract?: ApiRequestContractId;
  rules_version?: number;
  selection_reason?: "ADMIN_DIAGNOSTIC" | "ONLY_LEGAL_API" | "LOWEST_LOSS" | "PROTOCOL_MATCH" | "CHANNEL_DEFAULT" | "INSTANCE_DEFAULT" | "REMAINING_LOWEST_LOSS" | "REMAINING_PRIORITY";
  actual_upstream_method?: string;
  actual_upstream_url?: string;
  producer_profile?: SavedProducerProfile;
  patch?: {
    version_ids: string[];
    planned_rules?: SavedPatchRule[];
    result: "NOT_NEEDED" | "NOT_APPLIED" | "APPLIED" | "FAILED";
    evaluation_issue?: { code: "UNSUPPORTED_REQUEST_CONTRACT" | "DUPLICATE_SCOPE" | "INVALID_RULES" | "CONFLICT"; rule?: SavedPatchRule };
    overrides?: { lower: SavedPatchRule; higher: SavedPatchRule }[];
    conflicts?: { lower: SavedPatchRule; higher: SavedPatchRule }[];
    failed_rule?: SavedPatchRule;
  };
}
