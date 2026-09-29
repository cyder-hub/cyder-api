import { RouteName } from "@/router/route-names";
import type { RouteLocationRaw } from "vue-router";

export function buildLogicalAvailabilityLocation(
  logicalModelId: number,
  apiKeyId?: number | null,
): RouteLocationRaw {
  return {
    name: RouteName.LogicalModel,
    query: {
      logical_model_id: String(logicalModelId),
      ...(apiKeyId ? { api_key_id: String(apiKeyId) } : {}),
    },
  };
}

export function buildLogicalRecordLocation(
  _logicalModelId: number,
): RouteLocationRaw {
  return { name: RouteName.Record };
}
