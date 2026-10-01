export type PresetId =
  | "private_key"
  | "openai_api_key"
  | "anthropic_api_key"
  | "google_api_key"
  | "github_token"
  | "gitlab_token"
  | "aws_access_key_id";
export type SensitiveAction = "BLOCK" | "REPLACE";
export type DigestLength = 8 | 16 | 24 | 32 | 64;
export interface HashConfig {
  prefix: string;
  suffix: string;
  digest_length: DigestLength;
}
export type Replacement =
  | ({ mode: "HASH" } & HashConfig)
  | { mode: "CUSTOM"; text: string };
export interface PresetRule {
  rule_id: PresetId;
  enabled: boolean;
  action: SensitiveAction;
  hash: HashConfig;
}
export interface ExactRuleDraft {
  id: string | null;
  enabled: boolean;
  action: SensitiveAction;
  original: string;
  replacement: Replacement;
}
export interface ExactRule extends ExactRuleDraft {
  id: string;
  final_target: string;
}
export interface PolicyDraft {
  presets: PresetRule[];
  exact_rules: ExactRuleDraft[];
  excluded_provider_ids: number[];
}
export interface PresetDescriptor {
  rule_id: PresetId;
  description: string;
  format: string;
  default_prefix: string;
  default_suffix: string;
  example: string;
}
export type WarningCode =
  | "SHORT_UNICODE"
  | "ALL_WHITESPACE"
  | "FEW_DISTINCT_CHARACTERS"
  | "ALL_LETTERS"
  | "ALL_DIGITS"
  | "TARGET_CONTAINS_ORIGINAL";
export interface PolicyWarning {
  rule_id: string;
  field: "ORIGINAL" | "CUSTOM_TARGET";
  code: WarningCode;
}
export interface SensitiveLimits {
  exact_rules: number;
  exact_text_bytes: number;
  target_bytes: number;
  affix_bytes: number;
  candidates: number;
  mappings: number;
  mapping_bytes: number;
  preview_input_bytes: number;
  preview_output_bytes: number;
  policy_http_body_bytes: number;
  preview_http_body_bytes: number;
  digest_lengths: DigestLength[];
  exact_default_prefix: string;
  default_suffix: string;
  default_digest_length: DigestLength;
}
export interface SelfSensitiveContentView {
  revision: number;
  policy: {
    format_version: number;
    presets: PresetRule[];
    exact_rules: ExactRule[];
    excluded_provider_ids: number[];
  };
  catalog_version: number;
  catalog: PresetDescriptor[];
  providers: { id: number; key: string; name: string }[];
  limits: SensitiveLimits;
  warnings: PolicyWarning[];
}
export interface SensitiveRuleSummary {
  rule_id: { kind: "PRESET"; id: PresetId } | { kind: "EXACT"; id: string };
  action: SensitiveAction;
  candidates: number;
  replacements: number;
}
export interface SensitivePreview {
  outcome:
    | "DISABLED"
    | "PROVIDER_EXCLUDED"
    | "UNMATCHED"
    | "REPLACED"
    | "BLOCKED";
  status: string;
  result_text: string | null;
  restored_text: string | null;
  candidates: number;
  replacements: number;
  mappings: number;
  restorations: number;
  rules: SensitiveRuleSummary[];
  warnings: PolicyWarning[];
  failure_reason: string | null;
}
