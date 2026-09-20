import type { ModelCapability, ModelOperation } from "@/services/types";

export const MODEL_CAPABILITIES: readonly ModelCapability[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "CONVERSATION_IMAGE_OUTPUT",
  "HOSTED_IMAGE_TOOL",
];

export const CAPABILITY_OPERATION: Partial<Record<ModelCapability, ModelOperation>> = {
  CONVERSATION: "CONVERSATION",
  IMAGE_GENERATION: "IMAGE_GENERATION",
  IMAGE_EDIT: "IMAGE_EDIT",
  EMBEDDING: "EMBEDDING",
  RERANK: "RERANK",
  COUNT_TOKENS: "COUNT_TOKENS",
};

export function normalizeModelCapabilities(
  values: readonly ModelCapability[],
): ModelCapability[] {
  const selected = new Set(values);
  if (!selected.has("CONVERSATION")) {
    selected.delete("CONVERSATION_IMAGE_OUTPUT");
  }
  return MODEL_CAPABILITIES.filter((capability) => selected.has(capability));
}

export function setModelCapability(
  values: readonly ModelCapability[],
  capability: ModelCapability,
  selected: boolean,
): ModelCapability[] {
  const next = new Set(values);
  if (selected) {
    next.add(capability);
    if (capability === "CONVERSATION_IMAGE_OUTPUT") next.add("CONVERSATION");
  } else {
    next.delete(capability);
    if (capability === "CONVERSATION") next.delete("CONVERSATION_IMAGE_OUTPUT");
  }
  return normalizeModelCapabilities([...next]);
}

export function effectiveLogicalCapabilities(
  target: readonly ModelCapability[],
  mode: "FOLLOW_TARGET" | "ALLOW_ONLY",
  allowed: readonly ModelCapability[],
): ModelCapability[] {
  if (mode === "FOLLOW_TARGET") return normalizeModelCapabilities(target);
  const targetSet = new Set(target);
  return normalizeModelCapabilities(allowed.filter((item) => targetSet.has(item)));
}
