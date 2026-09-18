import type {
  ChannelConfig,
  ChannelDefinition,
  ChannelType,
} from "@/services/types";

export interface ChannelConfigDraft {
  channel_type: ChannelType;
  base_url: string;
  project: string;
  location: string;
  use_proxy: boolean;
}

export type ChannelConfigValidationCode =
  | "BASE_URL_REQUIRED"
  | "BASE_URL_INVALID"
  | "PROJECT_REQUIRED"
  | "PROJECT_INVALID"
  | "LOCATION_REQUIRED"
  | "LOCATION_INVALID";

export interface ChannelConfigValidationIssue {
  field: "base_url" | "project" | "location";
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
  };
}

export function switchChannelConfigDraft(
  current: ChannelConfigDraft,
  definition: ChannelDefinition,
): ChannelConfigDraft {
  return {
    channel_type: definition.channel_type,
    base_url:
      definition.config_shape === "VERTEX_DEPLOYMENT" ? "" : current.base_url,
    project:
      definition.config_shape === "VERTEX_DEPLOYMENT" ? current.project : "",
    location:
      definition.config_shape === "VERTEX_DEPLOYMENT" ? current.location : "",
    use_proxy: current.use_proxy,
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
      },
    };
  }
  return {
    channel_type: draft.channel_type as "OPENAI" | "ANTHROPIC" | "GEMINI",
    config: {
      base_url_override: draft.base_url.trim() || null,
      use_proxy: draft.use_proxy,
    },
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

export function validateChannelConfigDraft(
  draft: ChannelConfigDraft,
  definition: ChannelDefinition,
): ChannelConfigValidationIssue | null {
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
  if (definition.config_shape === "COMPATIBLE_API_ROOT" && !draft.base_url.trim()) {
    return { field: "base_url", code: "BASE_URL_REQUIRED" };
  }
  if (draft.base_url.trim() && !validApiRoot(draft.base_url)) {
    return { field: "base_url", code: "BASE_URL_INVALID" };
  }
  return null;
}

export function defaultGenerationApi(definition: ChannelDefinition) {
  return definition.apis.find((api) => api.is_default_generation) ?? null;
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
