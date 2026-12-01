import type {
  ChannelConfig,
  ChannelDefinition,
  ChannelType,
  ChannelApiId,
  GenerationApiPolicy,
} from "@/services/types";

export interface ChannelOptionsDraft {
  enforce_parameter_support: boolean;
  fixed_session_id?: string;
}

export interface ChannelConfigDraft {
  channel_type: ChannelType;
  base_url: string;
  project: string;
  location: string;
  use_proxy: boolean;
  generation_api_policy: GenerationApiPolicy;
  options: ChannelOptionsDraft;
}

export type ChannelConfigValidationCode =
  | "BASE_URL_REQUIRED"
  | "BASE_URL_INVALID"
  | "DEPLOYMENT_ROOT_REQUIRED"
  | "DEPLOYMENT_ROOT_VERSIONED"
  | "PROJECT_REQUIRED"
  | "PROJECT_INVALID"
  | "LOCATION_REQUIRED"
  | "LOCATION_INVALID"
  | "OPTIONS_INVALID"
  | "FIXED_SESSION_ID_INVALID"
  | "DEFAULT_API_INVALID"
  | "DEFAULT_API_DISABLED"
  | "DISABLED_API_INVALID"
  | "ALL_APIS_DISABLED";

export interface ChannelConfigValidationIssue {
  field:
    | "base_url"
    | "project"
    | "location"
    | "options"
    | "fixed_session_id"
    | "default_api"
    | "disabled_apis";
  code: ChannelConfigValidationCode;
}

function explicitBaseUrl(config: ChannelConfig | null | undefined): string {
  if (!config) return "";
  if ("base_url" in config.config) return config.config.base_url;
  if ("base_url_override" in config.config) {
    return config.config.base_url_override ?? "";
  }
  return "";
}

export function initialChannelOptions(definition?: ChannelDefinition): ChannelOptionsDraft {
  return definition?.options_shape === "OPENCODE_GO_FIXED_SESSION"
    ? { enforce_parameter_support: true, fixed_session_id: "" }
    : { enforce_parameter_support: true };
}

export function cloneChannelOptions(options: ChannelOptionsDraft): ChannelOptionsDraft {
  return { enforce_parameter_support: options.enforce_parameter_support,
    ...(options.fixed_session_id === undefined ? {} : { fixed_session_id: options.fixed_session_id }) };
}

function savedChannelOptions(
  definition: ChannelDefinition,
  config: ChannelConfig | null,
): ChannelOptionsDraft {
  const normalized =
    config?.channel_type === definition.channel_type ? config : null;
  if (normalized?.channel_type === "OPENCODE_GO") {
    return { ...initialChannelOptions(definition), fixed_session_id: normalized.config.options?.fixed_session_id ?? "" };
  }
  const options =
    normalized?.channel_type === "OPENROUTER"
      ? normalized.config.options
      : null;
  return options
    ? { enforce_parameter_support: options.enforce_parameter_support }
    : initialChannelOptions(definition);
}

export function cloneChannelConfigDraft(
  draft: ChannelConfigDraft,
): ChannelConfigDraft {
  return {
    channel_type: draft.channel_type,
    base_url: draft.base_url,
    project: draft.project,
    location: draft.location,
    use_proxy: draft.use_proxy,
    generation_api_policy: cloneGenerationApiPolicy(draft.generation_api_policy),
    options: cloneChannelOptions(draft.options),
  };
}

export function createChannelConfigDraft(
  definition: ChannelDefinition,
  config?: ChannelConfig | null,
): ChannelConfigDraft {
  const matching = config?.channel_type === definition.channel_type ? config : null;
  const vertex =
    matching && "project" in matching.config ? matching.config : null;
  return {
    channel_type: definition.channel_type,
    base_url: explicitBaseUrl(matching),
    project: vertex?.project ?? "",
    location: vertex?.location ?? "",
    use_proxy: matching?.config.use_proxy ?? false,
    generation_api_policy: matching?.config.generation_api_policy
      ? cloneGenerationApiPolicy(matching.config.generation_api_policy)
      : initialGenerationApiPolicy(definition),
    options: savedChannelOptions(definition, matching),
  };
}

export function switchChannelConfigDraft(
  current: ChannelConfigDraft,
  definition: ChannelDefinition,
  sourceDefinition?: ChannelDefinition,
): ChannelConfigDraft {
  if (current.channel_type === definition.channel_type) return cloneChannelConfigDraft(current);
  const sourceRootShape = sourceDefinition?.config_shape;
  const targetRootShape = definition.config_shape;
  const preservesBaseUrl =
    sourceRootShape !== undefined &&
    sourceRootShape !== "VERTEX_DEPLOYMENT" &&
    targetRootShape !== "VERTEX_DEPLOYMENT" &&
    (sourceRootShape === "DEPLOYMENT_ROOT") ===
      (targetRootShape === "DEPLOYMENT_ROOT");
  return {
    channel_type: definition.channel_type,
    base_url: preservesBaseUrl ? current.base_url : "",
    project:
      definition.config_shape === "VERTEX_DEPLOYMENT" ? current.project : "",
    location:
      definition.config_shape === "VERTEX_DEPLOYMENT" ? current.location : "",
    use_proxy: current.use_proxy,
    generation_api_policy: mapGenerationApiPolicy(current.generation_api_policy, sourceDefinition, definition),
    options: initialChannelOptions(definition),
  };
}

export function buildChannelConfig(
  draft: ChannelConfigDraft,
  definition: ChannelDefinition,
): ChannelConfig {
  if (draft.channel_type !== definition.channel_type) {
    throw new Error("Channel definition does not match the draft type");
  }
  if (definition.config_shape === "VERTEX_DEPLOYMENT") {
    return {
      channel_type: draft.channel_type as "VERTEX_AI",
      config: {
        project: draft.project.trim(),
        location: draft.location.trim(),
        use_proxy: draft.use_proxy,
        generation_api_policy: cloneGenerationApiPolicy(draft.generation_api_policy),
      },
    };
  }
  if (definition.config_shape === "COMPATIBLE_API_ROOT") {
    return {
      channel_type: draft.channel_type as
        | "OPENAI_COMPATIBLE"
        | "RESPONSES_COMPATIBLE"
        | "ANTHROPIC_COMPATIBLE"
        | "GEMINI_COMPATIBLE",
      config: {
        base_url: draft.base_url.trim(),
        use_proxy: draft.use_proxy,
        generation_api_policy: cloneGenerationApiPolicy(draft.generation_api_policy),
      },
    };
  }
  if (definition.config_shape === "DEPLOYMENT_ROOT") {
    return {
      channel_type: draft.channel_type as "CLIPROXYAPI" | "NEW_API",
      config: {
        base_url: draft.base_url.trim(),
        use_proxy: draft.use_proxy,
        generation_api_policy: cloneGenerationApiPolicy(draft.generation_api_policy),
      },
    };
  }
  const knownRootConfig = {
    base_url_override: draft.base_url.trim() || null,
    use_proxy: draft.use_proxy,
    generation_api_policy: cloneGenerationApiPolicy(draft.generation_api_policy),
  };
  if (definition.options_shape === "OPENROUTER_PARAMETER_SUPPORT") {
    return {
      channel_type: draft.channel_type as "OPENROUTER",
      config: {
        ...knownRootConfig,
        options: { enforce_parameter_support: draft.options.enforce_parameter_support },
      },
    };
  }
  if (definition.options_shape === "OPENCODE_GO_FIXED_SESSION") {
    return { channel_type: "OPENCODE_GO", config: { ...knownRootConfig,
      options: { fixed_session_id: draft.options.fixed_session_id?.trim() ? draft.options.fixed_session_id : null } } };
  }
  return {
    channel_type: draft.channel_type as
      | "OPENAI"
      | "ANTHROPIC"
      | "GEMINI"
      | "DEEPSEEK"
      | "CLINEPASS"
      | "SILICONFLOW"
      | "OPENCODE_ZEN"
      | "COMMAND_CODE"
      | "OLLAMA_CLOUD"
      | "XAI",
    config: knownRootConfig,
  };
}

function validResourceSegment(value: string, location = false): boolean {
  const trimmed = value.trim();
  const max = location ? 63 : 128;
  return (
    trimmed.length > 0 &&
    trimmed.length <= max &&
    /^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/.test(trimmed)
  );
}

function validApiRoot(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > 4096 || /[\s\\]/.test(trimmed)) return false;
  try {
    const url = new URL(trimmed);
    return (
      (url.protocol === "http:" || url.protocol === "https:") &&
      !!url.hostname &&
      !url.username &&
      !url.password &&
      !url.search &&
      !url.hash
    );
  } catch {
    return false;
  }
}

function endsInProtocolVersion(value: string): boolean {
  try {
    const segments = new URL(value).pathname
      .split("/")
      .filter(Boolean);
    const last = segments.at(-1)?.toLowerCase();
    return last === "v1" || last === "v1beta";
  } catch {
    return false;
  }
}

export function validateChannelConfigDraft(
  draft: ChannelConfigDraft,
  definition: ChannelDefinition,
  includePolicy = true,
): ChannelConfigValidationIssue | null {
  if (includePolicy) {
    const issue = validateGenerationApiPolicy(draft.generation_api_policy, definition);
    if (issue) return issue;
  }
  if (
    definition.options_shape === "OPENROUTER_PARAMETER_SUPPORT" &&
    typeof draft.options?.enforce_parameter_support !== "boolean"
  ) {
    return { field: "options", code: "OPTIONS_INVALID" };
  }
  if (definition.options_shape === "OPENCODE_GO_FIXED_SESSION") {
    const value = draft.options?.fixed_session_id;
    if (value != null && (typeof value !== "string" || (value.trim() !== "" &&
        (value !== value.trim() || /[\x00-\x1f\x7f-\x9f]/.test(value) || new TextEncoder().encode(value).length > 256)))) {
      return { field: "fixed_session_id", code: "FIXED_SESSION_ID_INVALID" };
    }
  }
  if (definition.config_shape === "VERTEX_DEPLOYMENT") {
    if (!draft.project.trim()) return { field: "project", code: "PROJECT_REQUIRED" };
    if (!validResourceSegment(draft.project)) {
      return { field: "project", code: "PROJECT_INVALID" };
    }
    if (!draft.location.trim()) {
      return { field: "location", code: "LOCATION_REQUIRED" };
    }
    if (!validResourceSegment(draft.location, true)) {
      return { field: "location", code: "LOCATION_INVALID" };
    }
    return null;
  }
  if (definition.config_shape === "DEPLOYMENT_ROOT" && !draft.base_url.trim()) {
    return { field: "base_url", code: "DEPLOYMENT_ROOT_REQUIRED" };
  }
  if (definition.config_shape === "COMPATIBLE_API_ROOT" && !draft.base_url.trim()) {
    return { field: "base_url", code: "BASE_URL_REQUIRED" };
  }
  if (draft.base_url.trim() && !validApiRoot(draft.base_url)) {
    return { field: "base_url", code: "BASE_URL_INVALID" };
  }
  if (
    definition.config_shape === "DEPLOYMENT_ROOT" &&
    endsInProtocolVersion(draft.base_url)
  ) {
    return { field: "base_url", code: "DEPLOYMENT_ROOT_VERSIONED" };
  }
  return null;
}

export function defaultGenerationApi(definition: ChannelDefinition, policy?: GenerationApiPolicy) {
  return definition.apis.find((api) => api.operations.includes("CONVERSATION") &&
    (policy ? api.id === policy.default_api && !policy.disabled_apis.includes(api.id) : api.is_default_generation)) ?? null;
}

export function cloneGenerationApiPolicy(policy: GenerationApiPolicy): GenerationApiPolicy {
  return { default_api: policy.default_api, disabled_apis: [...policy.disabled_apis] };
}

export function initialGenerationApiPolicy(definition: ChannelDefinition): GenerationApiPolicy {
  const api = defaultGenerationApi(definition);
  if (!api) throw new Error("Channel generation default is unavailable");
  return { default_api: api.id, disabled_apis: [] };
}

export function mapGenerationApiPolicy(policy: GenerationApiPolicy, source: ChannelDefinition | undefined, target: ChannelDefinition): GenerationApiPolicy {
  const map = (id: ChannelApiId) => {
    const contract = source?.apis.find((api) => api.id === id)?.request_contract;
    return target.apis.find((api) => api.operations.includes("CONVERSATION") &&
      (contract ? api.request_contract === contract : api.id === id))?.id;
  };
  return {
    default_api: map(policy.default_api) ?? initialGenerationApiPolicy(target).default_api,
    disabled_apis: [...new Set(policy.disabled_apis.flatMap((id) => map(id) ? [map(id)!] : []))],
  };
}

export function validateGenerationApiPolicy(policy: GenerationApiPolicy, definition: ChannelDefinition): ChannelConfigValidationIssue | null {
  const apis = definition.apis.filter((api) => api.operations.includes("CONVERSATION"));
  if (!apis.some((api) => api.id === policy.default_api)) return { field: "default_api", code: "DEFAULT_API_INVALID" };
  if (new Set(policy.disabled_apis).size !== policy.disabled_apis.length || policy.disabled_apis.some((id) => !apis.some((api) => api.id === id))) return { field: "disabled_apis", code: "DISABLED_API_INVALID" };
  if (apis.every((api) => policy.disabled_apis.includes(api.id))) return { field: "disabled_apis", code: "ALL_APIS_DISABLED" };
  if (policy.disabled_apis.includes(policy.default_api)) return { field: "default_api", code: "DEFAULT_API_DISABLED" };
  return null;
}

export function channelDefinitionByType(
  definitions: readonly ChannelDefinition[],
  channelType: ChannelType,
): ChannelDefinition | null {
  return (
    definitions.find((definition) => definition.channel_type === channelType) ?? null
  );
}

export function channelConfigConnectionSummary(
  config: ChannelConfig,
  definition: ChannelDefinition,
): { primary: string; uses_default: boolean; use_proxy: boolean } {
  if ("project" in config.config) {
    return {
      primary: `${config.config.project} / ${config.config.location}`,
      uses_default: false,
      use_proxy: config.config.use_proxy,
    };
  }
  const explicit =
    "base_url" in config.config
      ? config.config.base_url
      : config.config.base_url_override;
  return {
    primary: explicit || definition.default_base_url || "",
    uses_default: !explicit,
    use_proxy: config.config.use_proxy,
  };
}
