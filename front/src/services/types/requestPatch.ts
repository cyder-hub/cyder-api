import type { JsonValue } from "./shared";
import type { ChannelType } from "./providers";
import type { LogicalPublicNameImpact } from "./publicNames";

export type ApiRequestContractId =
  | "CHAT_COMPLETIONS"
  | "RESPONSES"
  | "IMAGES_GENERATIONS"
  | "IMAGES_EDITS"
  | "ANTHROPIC_MESSAGES"
  | "GEMINI_GENERATE_CONTENT"
  | "GEMINI_COUNT_TOKENS"
  | "OPENAI_EMBEDDINGS"
  | "COMPATIBLE_RERANK"
  | "SILICONFLOW_IMAGES"
  | "OPENROUTER_IMAGES"
  | "XAI_IMAGES_GENERATIONS"
  | "XAI_IMAGES_EDITS";

export type PatchCapableRequestContract =
  | "CHAT_COMPLETIONS"
  | "RESPONSES"
  | "ANTHROPIC_MESSAGES"
  | "GEMINI_GENERATE_CONTENT"
  | "SILICONFLOW_IMAGES"
  | "OPENROUTER_IMAGES";

export type RequestPatchPlacement = "HEADER" | "QUERY" | "BODY";
export type RequestPatchOperation = "SET" | "REMOVE";
export type RequestPatchApplicability =
  | "APPLICABLE"
  | "UNSUPPORTED_REQUEST_CONTRACT"
  | "DUPLICATE_SCOPE"
  | "INVALID_RULES";
export type RequestPatchVariantOrigin =
  | "ProviderBase"
  | "ModelBase"
  | "ProviderSuffix"
  | "ModelSuffix";
export type RequestPatchExplainStatus =
  | "Effective"
  | "Overridden"
  | "Conflicted"
  | "Masked"
  | "Dormant";
export type ChannelParameterRuleId =
  | "TemperatureRange"
  | "ProbabilityRange"
  | "PositiveInteger"
  | "NonNegativeInteger"
  | "GeminiOpenaiTokenBiasUnsupported"
  | "InvalidRuleJson"
  | "RuleBudget"
  | "KnownParameterShape";

export interface ChannelParameterViolation {
  rule_id: ChannelParameterRuleId;
  target: string;
}

export interface RequestPatchVariant {
  id: number;
  provider_id: number;
  request_contract: ApiRequestContractId;
  model_id: number | null;
  current_version_id: number;
  current_suffix: string | null;
  revision: number;
  is_enabled: boolean;
  expose_in_models: boolean;
  applicability: RequestPatchApplicability;
  parameter_violations: ChannelParameterViolation[];
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
}

export interface RequestPatchRule {
  version_id: number;
  ordinal: number;
  placement: RequestPatchPlacement;
  target: string;
  operation: RequestPatchOperation;
  value_json: string | null;
  description: string | null;
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
}

export interface RequestPatchVariantAggregate {
  variant: RequestPatchVariant;
  rules: RequestPatchRule[];
}

export interface RequestPatchRuleInput {
  placement: RequestPatchPlacement;
  target: string;
  operation: RequestPatchOperation;
  value_json: JsonValue | null;
  description: string | null;
}

export interface RequestPatchVariantInput {
  provider_id: number;
  request_contract: ApiRequestContractId;
  model_id: number | null;
  suffix: string | null;
  enabled: boolean;
  expose_in_models: boolean;
  rules: RequestPatchRuleInput[];
}

export interface RequestPatchVariantListResponse {
  provider_id: number;
  model_id: number | null;
  variants: RequestPatchVariantAggregate[];
  variant_count: number;
  rule_count: number;
}

export type RequestPatchMutationOperation = "CREATE" | "REPLACE" | "DELETE";
export type RequestPatchMutationClassification =
  | "FAMILY_UNCHANGED"
  | "PURE_ADDITION"
  | "DESTRUCTIVE";

export type RequestPatchMutationPreviewPayload =
  | { operation: "CREATE"; input: RequestPatchVariantInput }
  | { operation: "REPLACE"; variant_id: number; input: RequestPatchVariantInput }
  | { operation: "DELETE"; variant_id: number };

export type RequestPatchMutationApplyPayload =
  | {
      operation: "CREATE";
      variant_id: number;
      input: RequestPatchVariantInput;
      contract_version: 2;
      state_fingerprint: string;
    }
  | {
      operation: "REPLACE";
      variant_id: number;
      input: RequestPatchVariantInput;
      contract_version: 2;
      state_fingerprint: string;
    }
  | {
      operation: "DELETE";
      variant_id: number;
      contract_version: 2;
      state_fingerprint: string;
    };

export interface RequestPatchMutationPreview {
  operation: RequestPatchMutationOperation;
  classification: RequestPatchMutationClassification;
  impact: LogicalPublicNameImpact;
  state_fingerprint: string;
}

export interface RequestPatchRuleIdentity {
  variant_id: number;
  version_id: number;
  rule_ordinal: number;
}

export interface RequestPatchLayerState {
  origin: RequestPatchVariantOrigin;
  variant_id: number | null;
  version_id: number | null;
  enabled: boolean;
  applicability: RequestPatchApplicability;
  applicability_violations: ChannelParameterViolation[];
  rule_count: number;
  expose_in_models: boolean;
  status: RequestPatchExplainStatus;
  reason: string | null;
}

export interface RequestPatchEffectiveRule {
  placement: RequestPatchPlacement;
  target: string;
  operation: RequestPatchOperation;
  value_json: string | null;
  source_variant_id: number;
  source_version_id: number;
  source_rule_ordinal: number;
  source_origin: RequestPatchVariantOrigin;
  overridden_rules: RequestPatchRuleIdentity[];
  description: string | null;
}

export interface RequestPatchExplainRule extends RequestPatchRule {
  variant_id: number;
}

export interface RequestPatchExplainEntry {
  rule: RequestPatchExplainRule;
  origin: RequestPatchVariantOrigin;
  status: RequestPatchExplainStatus;
  effective_rule: RequestPatchRuleIdentity | null;
  conflict_with_rules: RequestPatchRuleIdentity[];
  message: string | null;
}

export interface RequestPatchConflict {
  lower_priority_variant_id: number;
  lower_priority_version_id: number;
  lower_priority_rule_ordinal: number;
  higher_priority_variant_id: number;
  higher_priority_version_id: number;
  higher_priority_rule_ordinal: number;
  lower_priority_origin: RequestPatchVariantOrigin;
  higher_priority_origin: RequestPatchVariantOrigin;
  placement: RequestPatchPlacement;
  lower_priority_target: string;
  higher_priority_target: string;
  reason: string;
}

export interface RequestPatchEvaluation {
  provider_id: number;
  request_contract: ApiRequestContractId;
  applicability: RequestPatchApplicability;
  applicability_violations: ChannelParameterViolation[];
  model_id: number | null;
  suffix: string | null;
  layers: RequestPatchLayerState[];
  effective_rules: RequestPatchEffectiveRule[];
  explain: RequestPatchExplainEntry[];
  conflicts: RequestPatchConflict[];
  has_conflicts: boolean;
  exposed_in_models: boolean;
  executable: boolean;
  failure_reason: string | null;
}

export interface RequestPatchExplainResponse {
  historical_snapshot: false;
  provider_id: number;
  channel_type: ChannelType;
  request_contract: ApiRequestContractId;
  model_id: number | null;
  suffix: string | null;
  evaluation: RequestPatchEvaluation;
}
