import type { RouteLocationRaw } from "vue-router";

import { buildCostContextLocation } from "../../cost/composables/costContextLinks.ts";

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

export function buildLogicalCostLocation(
  logicalModelId: number,
): RouteLocationRaw {
  return buildCostContextLocation({ logical_model_id: logicalModelId });
}
