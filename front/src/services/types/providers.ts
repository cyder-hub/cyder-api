import type {
  ModelDetailResponse,
  ModelCapability,
  ModelOperation,
} from "./models";
import type { RequestPatchVariantAggregate } from "./requestPatch";
import type { ApiRequestContractId } from "./requestPatch";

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

export type ChannelType =
  | "OPENAI"
  | "ANTHROPIC"
  | "GEMINI"
  | "DEEPSEEK"
  | "CLINEPASS"
  | "CLIPROXYAPI"
  | "SILICONFLOW"
  | "VERTEX_AI"
  | "OPENAI_COMPATIBLE"
  | "RESPONSES_COMPATIBLE"
  | "ANTHROPIC_COMPATIBLE"
  | "GEMINI_COMPATIBLE"
  | "OPENROUTER"
  | "OPENCODE_ZEN"
  | "XAI"
  | "NEW_API";

export type ChannelOptionsShape =
  | "NONE"
  | "OPENROUTER_PARAMETER_SUPPORT";

export type ChannelConfigShape =
  | "KNOWN_API_ROOT"
  | "COMPATIBLE_API_ROOT"
  | "DEPLOYMENT_ROOT"
  | "VERTEX_DEPLOYMENT";
export type ChannelCredentialForm = "API_KEY" | "VERTEX_SERVICE_ACCOUNT";
export type ChannelApiId =
  | "responses"
  | "chat_completions"
  | "images_generations"
  | "images_edits"
  | "embeddings"
  | "messages"
  | "generate_content"
  | "count_tokens"
  | "openai_chat"
  | "openai_embeddings"
  | "rerank";
export type ChannelRequestOperation =
  | "CONVERSATION"
  | "IMAGE_GENERATION"
  | "IMAGE_EDIT"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS";

export interface ChannelApiDefinition {
  id: ChannelApiId;
  request_contract: ApiRequestContractId;
  operations: ChannelRequestOperation[];
  supports_streaming: boolean;
  is_default_generation: boolean;
  auth: string;
  endpoint: string;
  constraint_policy: string;
  response_adapter: string;
}

export interface ChannelDefinition {
  config_structure_version: number;
  channel_type: ChannelType;
  rules_version: number;
  credential_form: ChannelCredentialForm;
  config_shape: ChannelConfigShape;
  options_shape: ChannelOptionsShape;
  default_base_url: string | null;
  allows_base_url_override: boolean;
  model_discovery: { supported: boolean; public_catalog: boolean };
  apis: ChannelApiDefinition[];
}

export interface GenerationApiPolicy {
  default_api: ChannelApiId;
  disabled_apis: ChannelApiId[];
}

export interface KnownApiRootConfig {
  generation_api_policy: GenerationApiPolicy;
  base_url_override: string | null;
  use_proxy: boolean;
}

export interface CompatibleApiRootConfig {
  generation_api_policy: GenerationApiPolicy;
  base_url: string;
  use_proxy: boolean;
}

export interface DeploymentRootConfig {
  generation_api_policy: GenerationApiPolicy;
  base_url: string;
  use_proxy: boolean;
}

export interface OpenRouterOptions {
  enforce_parameter_support: boolean;
}

export interface OpenRouterChannelConfig {
  generation_api_policy: GenerationApiPolicy;
  base_url_override: string | null;
  use_proxy: boolean;
  options?: OpenRouterOptions;
}

export interface VertexChannelConfig {
  generation_api_policy: GenerationApiPolicy;
  project: string;
  location: string;
  use_proxy: boolean;
}

export type ChannelConfig =
  | { channel_type: "DEEPSEEK"; config: KnownApiRootConfig }
  | { channel_type: "CLINEPASS"; config: KnownApiRootConfig }
  | { channel_type: "SILICONFLOW"; config: KnownApiRootConfig }
  | { channel_type: "OPENCODE_ZEN"; config: KnownApiRootConfig }
  | { channel_type: "XAI"; config: KnownApiRootConfig }
  | { channel_type: "OPENROUTER"; config: OpenRouterChannelConfig }
  | { channel_type: "CLIPROXYAPI"; config: DeploymentRootConfig }
  | { channel_type: "NEW_API"; config: DeploymentRootConfig }
  | { channel_type: "OPENAI"; config: KnownApiRootConfig }
  | { channel_type: "ANTHROPIC"; config: KnownApiRootConfig }
  | { channel_type: "GEMINI"; config: KnownApiRootConfig }
  | { channel_type: "VERTEX_AI"; config: VertexChannelConfig }
  | { channel_type: "OPENAI_COMPATIBLE"; config: CompatibleApiRootConfig }
  | { channel_type: "RESPONSES_COMPATIBLE"; config: CompatibleApiRootConfig }
  | { channel_type: "ANTHROPIC_COMPATIBLE"; config: CompatibleApiRootConfig }
  | { channel_type: "GEMINI_COMPATIBLE"; config: CompatibleApiRootConfig };

export interface ProviderBase {
  id: number;
  current_version_id: number;
  revision: number;
  provider_key: string;
  name: string;
  balance_query_config: ProviderBalanceQueryConfig | null;
  is_enabled: boolean;
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
  credential_selection_mode: "QUEUE" | "RANDOM";
  channel_type: ChannelType;
  config_structure_version: number;
  channel_config: ChannelConfig;
}

export interface ProviderSummaryItem {
  id: number;
  provider_key: string;
  name: string;
  is_enabled: boolean;
  channel_type: ChannelType;
  balance_query_available: boolean;
}

export interface ProviderCredentialSummary {
  id: number;
  provider_id: number;
  credential_form: ChannelCredentialForm;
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

export type ProviderModelDetail = ModelDetailResponse;

export interface ProviderListItem {
  provider: ProviderBase;
  models: ProviderModelDetail[];
  provider_credentials: ProviderCredentialSummary[];
  request_patch_variants: RequestPatchVariantAggregate[];
}

export type ModelDiscoveryReason = "UNSUPPORTED" | "INVALID_CONFIGURATION" | "INVALID_CREDENTIAL" | "INVALID_STRUCTURE" | "ID_TOO_LONG" | "INVALID_CURSOR" | "REPEATED_CURSOR" | "NO_PROGRESS" | "PAGE_LIMIT" | "ENTRY_LIMIT" | "TIMEOUT" | "TRANSPORT" | "UPSTREAM_HTTP" | "INVALID_JSON" | "INVALID_BODY" | "RAW_BODY_LIMIT" | "DECODED_BODY_LIMIT" | "TOTAL_RAW_BODY_LIMIT" | "TOTAL_DECODED_BODY_LIMIT" | "PROJECTION_LIMIT" | "CONTEXT_CHANGED";

export interface ModelDiscoveryEntry {
  id: string;
  issue: "INVALID_NAME" | null;
  existing_model_id: number | null;
  existing_model_revision: number | null;
  public_name_conflict: boolean;
}

export interface ModelDiscoveryResponse {
  provider_id: number;
  provider_revision: number;
  credential_id: number;
  channel_type: ChannelType;
  public_catalog: boolean;
  completeness: "COMPLETE" | "INCOMPLETE";
  reason: ModelDiscoveryReason | null;
  upstream_status: number | null;
  pages_read: number;
  duplicates: number;
  missing_ids: number;
  models: ModelDiscoveryEntry[];
}

export type ImportModelStatus = "CREATED" | "EXISTS" | "FAILED" | "COMMITTED_SYNC_FAILED";
export type ImportModelReason = "INVALID_NAME" | "PUBLIC_NAME_CONFLICT" | "PROVIDER_NOT_FOUND" | "PROVIDER_REVISION_CONFLICT" | "PERSISTENCE" | "RUNTIME_SYNC" | "UNAVAILABLE";
export interface ImportModelResult {
  upstream_id: string;
  status: ImportModelStatus;
  reason: ImportModelReason | null;
  model_id: number | null;
  model_revision: number | null;
}
export interface ImportModelsResponse {
  provider_id: number;
  expected_provider_revision: number;
  results: ImportModelResult[];
}

export interface ChannelSwitchModelImpact {
  model_id: number;
  capabilities: ModelCapability[];
  operations: Array<{
    operation: ModelOperation;
    channel_compatible: boolean;
    executable: boolean;
    failure_reason: string | null;
  }>;
  model_enabled: boolean;
}

export interface ChannelSwitchPatchImpact {
  current_api_enabled: boolean;
  api_enabled: boolean;
  variant_id: number;
  request_contract: ApiRequestContractId;
  model_id: number | null;
  suffix: string | null;
  enabled: boolean;
  expose_in_models: boolean;
  current_applicability: string;
  applicability: string;
  public_name_reserved: boolean;
  directory_visibility_may_change: boolean;
}

export interface ChannelSwitchPreview {
  generation_policy_switch: {
    policy: GenerationApiPolicy;
    cleared_apis: ChannelApiId[];
    default_reset: boolean;
    issues: string[];
  };
  provider_id: number;
  current_channel_type: ChannelType;
  target_channel_type: ChannelType;
  proposed_config: ChannelConfig;
  cleared_fields: Array<"BASE_URL" | "PROJECT" | "LOCATION">;
  expected_credential_form: ChannelCredentialForm;
  incompatible_credential_ids: number[];
  models: ChannelSwitchModelImpact[];
  patches: ChannelSwitchPatchImpact[];
}

export type ProviderCheckPayload = (
  | { model_id: number; draft_model?: never }
  | {
      model_id?: never;
      draft_model: { upstream_model_name: string };
    }
) &
  (
    | { provider_credential_id: number; provider_credential?: never }
    | { provider_credential_id?: never; provider_credential: string }
  ) & {
    draft_channel?: {
      channel_type: ChannelType;
      channel_config: ChannelConfig;
    };
  };

export interface ProviderCheckResponse {
  success: boolean;
  message: string;
  provider_id: number;
  channel_api: { channel_type: ChannelType; api_id: ChannelApiId };
  request_contract: string;
  provider_credential_id: number | null;
}

export interface ProviderBootstrapPayload {
  provider_key: string;
  name: string;
  channel_type: ChannelType;
  channel_config: ChannelConfig;
  credential_selection_mode?: "QUEUE" | "RANDOM";
  credential: string;
  credential_description?: string | null;
  perform_check?: boolean;
}

export interface ProviderBootstrapResponse {
  provider: ProviderBase;
  created_credential: ProviderCredentialSummary;
  check_result: ProviderCheckResponse | null;
}

export interface ProviderCreatePayload {
  provider_key: string;
  name: string;
  is_enabled?: boolean;
  credential_selection_mode?: "QUEUE" | "RANDOM";
  channel_type: ChannelType;
  channel_config: ChannelConfig;
}

export interface ProviderUpdatePayload {
  expected_revision: number;
  name: string;
  is_enabled: boolean;
  credential_selection_mode: "QUEUE" | "RANDOM";
  channel_type: ChannelType;
  channel_config: ChannelConfig;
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
