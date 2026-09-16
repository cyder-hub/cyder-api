import type {
  BillingMode,
  ModelDetail,
  ModelDetailModel,
  ModelKind,
} from "./models";
import type { RequestPatchVariantAggregate } from "./requestPatch";
import type { LogicalPublicNameImpact } from "./publicNames";

export type UpstreamProfileType =
  | "OPENAI"
  | "OPENAI_COMPATIBLE"
  | "GEMINI_OPENAI"
  | "GEMINI"
  | "VERTEX"
  | "ANTHROPIC"
  | "RESPONSES";
export type ReportedCostProfile = "NONE" | "OPENROUTER_USAGE_COST_USD";
export type ProviderBalanceAuthType =
  | "BEARER_API_KEY"
  | "ANTHROPIC_API_KEY"
  | "GEMINI_API_KEY"
  | "VERTEX_OAUTH";

export interface ProviderBalanceQueryConfig {
  url: string;
  auth_type: ProviderBalanceAuthType;
  currency: string;
  use_proxy: boolean;
  expression: string;
}

export interface ProviderBalanceQueryOptions {
  auth_types: ProviderBalanceAuthType[];
  currency_registry: {
    published_at: string;
    snapshot_at: string;
    active_codes: string[];
  };
}

export type ProviderBalanceQueryStatus = "SUCCESS" | "PARTIAL" | "FAILED";
export type ProviderBalanceQueryErrorCode =
  | "CREDENTIAL_UNAVAILABLE"
  | "PROXY_NOT_CONFIGURED"
  | "AUTH_FAILED"
  | "TIMEOUT"
  | "CONNECT_ERROR"
  | "UPSTREAM_HTTP_ERROR"
  | "RESPONSE_TOO_LARGE"
  | "UNSUPPORTED_ENCODING"
  | "INVALID_JSON"
  | "EXPRESSION_ERROR"
  | "CANCELLED"
  | "INTERNAL_ERROR"
  | "SUM_OVERFLOW";

export interface ProviderBalanceQueryError {
  code: ProviderBalanceQueryErrorCode;
  message: string;
  http_status: number | null;
}

export interface ProviderBalanceKeyResult {
  credential_id: number;
  description: string | null;
  key_prefix: string;
  key_last4: string;
  balance: string | null;
  attempted_at: number;
  completed_at: number;
  duration_ms: number;
  error: ProviderBalanceQueryError | null;
}

export interface ProviderBalanceItemResult {
  provider_id: number;
  provider_revision: number;
  currency: string;
  status: ProviderBalanceQueryStatus;
  balance: string | null;
  success_count: number;
  failure_count: number;
  keys: ProviderBalanceKeyResult[];
  error: ProviderBalanceQueryError | null;
}

export interface ProviderBalanceBatchResult {
  started_at: number;
  completed_at: number;
  items: ProviderBalanceItemResult[];
}

// ========== Provider Types ==========
export interface ProviderBase {
  id: number;
  revision: number;
  provider_key: string;
  name: string;
  balance_query_config: ProviderBalanceQueryConfig | null;
  is_enabled: boolean;
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
  credential_selection_mode: "QUEUE" | "RANDOM";
  upstream_sources: UpstreamSource[];
}

interface UpstreamSourceCommon {
  id: number;
  revision: number;
  provider_id: number;
  base_url: string;
  base_url_is_default: boolean;
  use_proxy: boolean;
  is_enabled: boolean;
  is_default: boolean;
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
}

export type UpstreamSource =
  | (UpstreamSourceCommon & {
      profile_type: "OPENAI" | "GEMINI_OPENAI";
      reported_cost_profile: "NONE";
      chat_completions_enabled: boolean;
      chat_completions_path_override: string | null;
      embeddings_enabled: boolean;
      embeddings_path_override: string | null;
      rerank_enabled?: never;
      rerank_path_override?: never;
    })
  | (UpstreamSourceCommon & {
      profile_type: "OPENAI_COMPATIBLE";
      reported_cost_profile: ReportedCostProfile;
      chat_completions_enabled: boolean;
      chat_completions_path_override: string | null;
      embeddings_enabled: boolean;
      embeddings_path_override: string | null;
      rerank_enabled: boolean;
      rerank_path_override: string | null;
    })
  | (UpstreamSourceCommon & {
      profile_type: "GEMINI" | "VERTEX" | "ANTHROPIC" | "RESPONSES";
      reported_cost_profile: "NONE";
      chat_completions_enabled?: never;
      chat_completions_path_override?: never;
      embeddings_enabled?: never;
      embeddings_path_override?: never;
      rerank_enabled?: never;
      rerank_path_override?: never;
    });

interface SourceLifecyclePayload {
  use_proxy: boolean;
  is_enabled: boolean;
  is_default: boolean;
}

export type UpstreamSourcePayload =
  | (SourceLifecyclePayload & {
      profile_type: "OPENAI" | "GEMINI_OPENAI";
      reported_cost_profile?: "NONE";
      base_url?: string | null;
      chat_completions_enabled?: boolean;
      chat_completions_path_override?: string;
      embeddings_enabled?: boolean;
      embeddings_path_override?: string;
    })
  | (SourceLifecyclePayload & {
      profile_type: "OPENAI_COMPATIBLE";
      reported_cost_profile?: ReportedCostProfile;
      base_url: string;
      chat_completions_enabled?: boolean;
      chat_completions_path_override?: string;
      embeddings_enabled?: boolean;
      embeddings_path_override?: string;
      rerank_enabled?: boolean;
      rerank_path_override?: string;
    })
  | (SourceLifecyclePayload & {
      profile_type: "GEMINI" | "VERTEX" | "ANTHROPIC" | "RESPONSES";
      reported_cost_profile?: "NONE";
      base_url: string;
    });

export interface UpstreamSourceUpdatePayload {
  expected_revision: number;
  reported_cost_profile?: ReportedCostProfile;
  base_url?: string | null;
  use_proxy?: boolean;
  chat_completions_enabled?: boolean;
  chat_completions_path_override?: string | null;
  embeddings_enabled?: boolean;
  embeddings_path_override?: string | null;
  rerank_enabled?: boolean;
  rerank_path_override?: string | null;
  is_enabled?: boolean;
}

export interface ProviderSummaryItem {
  id: number;
  provider_key: string;
  name: string;
  is_enabled: boolean;
  source_count: number;
  enabled_source_count: number;
  default_source_id: number | null;
  default_source_profile_type: string | null;
  balance_query_available: boolean;
}

export interface ProviderCredentialSummary {
  id: number;
  provider_id: number;
  description: string | null;
  key_prefix: string;
  key_last4: string;
  is_enabled: boolean;
  created_at: number;
  updated_at: number;
}

export interface ProviderCredentialReveal extends ProviderCredentialSummary {
  api_key: string;
}

export interface ProviderListItem {
  provider: ProviderBase;
  models: ModelDetail[];
  provider_credentials: ProviderCredentialSummary[];
  request_patch_variants: RequestPatchVariantAggregate[];
}


// ========== Provider CRUD Payloads ==========
export type SourceImpactAction =
  | "DISABLE"
  | "DELETE"
  | "SET_DEFAULT"
  | "UNSET_DEFAULT";

export interface SourceImpactProtocolSummary {
  downstream_protocol: string;
  selection_changed_count: number;
  would_become_unselectable_count: number;
}

export interface SourceImpactReport {
  action: SourceImpactAction;
  provider_id: number;
  source_id: number;
  inherit_all_model_count: number;
  explicit_binding_model_count: number;
  explicit_default_model_count: number;
  source_variant_count: number;
  model_variant_count: number;
  request_patch_rule_count: number;
  protocols: SourceImpactProtocolSummary[];
  public_name_impact?: LogicalPublicNameImpact;
  state_fingerprint?: string;
}

export interface PublicNameApplyPayload {
  contract_version: 1;
  state_fingerprint: string;
}

export type ProviderCheckPayload = (
  | {
      model_id: number;
      draft_model?: never;
    }
  | {
      model_id?: never;
      draft_model: {
        model_kind: "CHAT";
        upstream_model_name: string;
      };
    }
) & {
  provider_credential_id?: number;
  provider_credential?: string;
};

export interface ProviderCheckResponse {
  source_id: number;
  profile_type: string;
  provider_credential_id: number | null;
}

export interface ProviderBootstrapPayload {
  initial_source: UpstreamSourcePayload;
  credential_secret: string;
  public_name: string;
  model_kind: ModelKind;
  billing_mode: BillingMode;
  key: string;
  name?: string;
  upstream_model_name?: string | null;
  save_and_test?: boolean;
  credential_description?: string | null;
}

export interface ProviderBootstrapResponse {
  provider?: ProviderBase;
  created_credential?: ProviderCredentialSummary | null;
  // The bootstrap API returns the raw Model core row. Source Config is
  // hydrated from the returned Provider Sources by the provider editor.
  created_model?: ModelDetailModel | null;
  provider_name?: string | null;
  provider_key?: string | null;
  check_result?: ProviderBootstrapCheckResult | null;
}

export interface ProviderBootstrapCheckResult {
  status: "success" | "failed" | "check_skipped";
  message: string;
}

export interface ProviderCreatePayload {
  key: string;
  name: string;
  is_enabled?: boolean;
  credential_selection_mode?: "QUEUE" | "RANDOM";
  initial_source?: UpstreamSourcePayload;
}

export interface ProviderUpdatePayload {
  expected_revision: number;
  name: string;
  is_enabled?: boolean;
  credential_selection_mode?: "QUEUE" | "RANDOM";
  default_source_id?: number | null;
  balance_query_config?: ProviderBalanceQueryConfig | null;
}

export interface ProviderCredentialCreatePayload {
  api_key: string;
  description?: string | null;
}

export interface ProviderCredentialUpdatePayload {
  description: string | null;
  is_enabled: boolean;
}
