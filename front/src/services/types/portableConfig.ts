export type PortableConfigActivationState =
  | "NO_IMPORT"
  | "ACTIVE"
  | "RESTART_REQUIRED";

export type PortableConfigTargetEligibility = "CLEAN" | "NON_EMPTY";

export type PortableConfigPreviewState = "READY_TO_APPLY";

export type PortableConfigApplyOutcome =
  | "APPLIED_RESTART_REQUIRED"
  | "ALREADY_APPLIED_RESTART_REQUIRED"
  | "ALREADY_APPLIED";

export type PortableConfigCompatibilityKind =
  | "PRESERVED"
  | "MAPPED"
  | "RESET_WITH_WARNING"
  | "BLOCKED";

export interface PortableConfigManagerError {
  code: number;
  msg: string;
  details?: PortableConfigTargetNonEmptyDetails;
}

export interface PortableConfigTargetNonEmptyDetails {
  provider_connectivity: number;
  physical_model: number;
  logical_model: number;
  request_patch: number;
  cost_configuration: number;
}

export interface PortableConfigInspectResponse {
  structure: "UNTRUSTED_METADATA" | string;
  versions: {
    container: number;
    resource_schema: number;
  };
  exported_at: number;
  modules: PortableConfigInspectModule[];
  file_size: number;
  ciphertext_len: number;
  digest: string;
  checks: {
    structure: string;
    digest: string;
    compatibility: string;
  };
}

export type PortableConfigInspectModule =
  | {
      module: "PROVIDER_CONNECTIVITY";
      schema_version: number;
      providers: number;
      sources: number;
      provider_credentials: number;
    }
  | {
      module: "PHYSICAL_MODEL";
      schema_version: number;
      physical_models: number;
      source_selections?: number;
      source_bindings?: number;
    }
  | {
      module: "LOGICAL_MODEL";
      schema_version: number;
      logical_models: number;
    }
  | {
      module: "REQUEST_PATCH";
      schema_version: number;
      patch_variants: number;
      patch_rules: number;
    }
  | {
      module: "COST_CONFIGURATION";
      schema_version: number;
      rate_cards: number;
      rate_versions: number;
      price_bands: number;
      price_items: number;
      time_windows: number;
      model_bindings?: number;
      model_rate_card_bindings?: number;
      promotions?: number;
      pricing_adjustments?: number;
    }
  | {
      module: "DOWNSTREAM_API_KEY";
      schema_version: number;
      api_keys: number;
    };

export interface PortableConfigSafeModuleSummary {
  providers: number;
  sources: number;
  provider_credentials: number;
  physical_models: number;
  source_bindings: number;
  logical_models: number;
  patch_variants: number;
  patch_rules: number;
  rate_cards: number;
  rate_versions: number;
  price_bands: number;
  price_items: number;
  time_windows: number;
  model_rate_card_bindings: number;
  pricing_adjustments: number;
  api_keys: number;
}

export interface PortableConfigImportKeyPlan {
  will_import: number;
  skipped_existing: number;
  skipped_expired: number;
  plaintext_credentials: number;
  verifier_only_credentials: number;
}

export interface PortableConfigSafePreviewDetails {
  providers: PortableConfigSafeProviderPreview[];
  physical_models: PortableConfigSafePhysicalModelPreview[];
  logical_models: PortableConfigSafeLogicalModelPreview[];
  patch_variants: PortableConfigSafePatchVariantPreview[];
  rate_cards: PortableConfigSafeRateCardPreview[];
  model_rate_card_bindings: PortableConfigSafeModelRateCardBindingPreview[];
  pricing_adjustments: PortableConfigSafePricingAdjustmentPreview[];
  downstream_api_keys: PortableConfigSafeDownstreamApiKeyPreview[];
}

export interface PortableConfigSafeProviderPreview {
  provider_key: string;
  name: string;
  is_enabled: boolean;
  credential_selection_mode: "QUEUE" | "RANDOM";
  sources: PortableConfigSafeSourcePreview[];
  credentials: PortableConfigSafeProviderCredentialPreview[];
}

export interface PortableConfigSafeSourcePreview {
  profile_type: string;
  reported_cost_profile: string;
  is_enabled: boolean;
  is_default: boolean;
  chat_completions_enabled: boolean | null;
  embeddings_enabled: boolean | null;
  rerank_enabled: boolean | null;
  physical_model_dependencies: number;
  patch_variant_dependencies: number;
}

export interface PortableConfigSafeProviderCredentialPreview {
  description: string | null;
  is_enabled: boolean;
  key_prefix: string;
  key_last4: string;
}

export interface PortableConfigSafePhysicalModelPreview {
  public_name: string;
  upstream_model_name: string;
  provider_key: string;
  model_kind: "CHAT" | "EMBEDDING" | "RERANK";
  source_selection_mode: "INHERIT_ALL" | "EXPLICIT";
  billing_mode: "FREE" | "METERED";
  is_enabled: boolean;
  direct_access_enabled: boolean;
  source_binding_count: number;
  default_source_binding_count: number;
}

export interface PortableConfigSafeLogicalModelPreview {
  public_name: string;
  description: string | null;
  model_kind: "CHAT" | "EMBEDDING" | "RERANK";
  target_model_public_name: string;
  is_enabled: boolean;
}

export interface PortableConfigSafePatchVariantPreview {
  source_profile_type: string;
  model_public_name: string | null;
  suffix: string | null;
  is_enabled: boolean;
  expose_in_models: boolean;
  rule_count: number;
}

export interface PortableConfigSafeRateCardPreview {
  name: string;
  name_key: string;
  description: string | null;
  model_kind: "CHAT" | "EMBEDDING" | "RERANK";
  currency_code: string;
  archived: boolean;
  versions: PortableConfigSafeRateVersionPreview[];
}

export interface PortableConfigSafeRateVersionPreview {
  version_no: number;
  effective_from: number;
  price_band_count: number;
  price_item_count: number;
  time_window_count: number;
}

export interface PortableConfigSafeModelRateCardBindingPreview {
  model_public_name: string;
  rate_card_name: string;
}

export interface PortableConfigSafePricingAdjustmentPreview {
  name: string;
  status: "FUTURE" | "ACTIVE" | "ENDED" | "STOPPED";
  target: string;
  starts_at: number;
  ends_at: number;
  factor_ppm: number;
}

export interface PortableConfigSafeDownstreamApiKeyPreview {
  name: string;
  description: string | null;
  expires_at: number | null;
  account_currency: "CNY" | "USD";
  credential_kind: "PLAINTEXT_SECRET" | "SHA256_VERIFIER_V1";
  credential_mask: string;
  credential_capability: "REVEALABLE" | "AUTHENTICATION_ONLY";
}

export interface PortableConfigCompatibilityDisposition {
  field_category: string;
  disposition: PortableConfigCompatibilityKind;
  message: string;
}

export interface PortableConfigPreviewResponse {
  preview_contract_version: number;
  state: PortableConfigPreviewState;
  manifest_id: string;
  package_digest: string;
  plan_fingerprint: string;
  configuration_target_eligibility: PortableConfigTargetEligibility;
  modules: PortableConfigSafeModuleSummary;
  details: PortableConfigSafePreviewDetails;
  key_plan: PortableConfigImportKeyPlan;
  dispositions: PortableConfigCompatibilityDisposition[];
  reset_warnings: string[];
}

export interface PortableConfigStatus {
  activation_state: PortableConfigActivationState;
  configuration_target_eligibility: PortableConfigTargetEligibility;
  last_import: PortableConfigSafeLastImport | null;
}

export interface PortableConfigSafeLastImport {
  container_version: number;
  resource_schema_version: number;
  exported_at: number;
  applied_at: number;
  modules: PortableConfigSafeModuleSummary;
  inserted: PortableConfigSafeInsertSummary;
}

export interface PortableConfigSafeInsertSummary {
  providers: number;
  sources: number;
  provider_credentials: number;
  physical_models: number;
  source_bindings: number;
  logical_models: number;
  patch_variants: number;
  patch_rules: number;
  rate_cards: number;
  rate_versions: number;
  price_bands: number;
  price_items: number;
  time_windows: number;
  model_rate_card_bindings: number;
  pricing_adjustments: number;
  api_keys: number;
  skipped_existing: number;
  skipped_expired: number;
}

export interface PortableConfigApplyResponse {
  outcome: PortableConfigApplyOutcome;
  last_import: PortableConfigSafeLastImport;
}

export interface PortableConfigApplyExpected {
  preview_contract_version: number;
  manifest_id: string;
  package_digest: string;
  plan_fingerprint: string;
}

export interface PortableConfigExportDownload {
  blob: Blob;
  filename: string;
  content_type: string;
  content_length: number | null;
  exported_keys: number | null;
  skipped_disabled_keys: number | null;
  skipped_deleted_keys: number | null;
  skipped_expired_keys: number | null;
  skipped_invalid_credential_keys: number | null;
}
