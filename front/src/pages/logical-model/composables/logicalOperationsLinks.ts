import type { RouteLocationRaw } from "vue-router";

export function buildLogicalAvailabilityLocation(
  logicalModelId: number,
  apiKeyId?: number | null,
): RouteLocationRaw {
  return {
    name: "LogicalModel",
    query: {
      logical_model_id: String(logicalModelId),
      ...(apiKeyId ? { api_key_id: String(apiKeyId) } : {}),
    },
  };
}

export function buildLogicalRecordLocation(
  logicalModelId: number,
): RouteLocationRaw {
  return {
    name: "Record",
    query: { logical_model_id: String(logicalModelId) },
  };
}
