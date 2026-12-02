export const LOGICAL_MODEL_ID_QUERY = "logical_model_id";
export const API_KEY_ID_QUERY = "api_key_id";

export type AvailabilityQueryValue =
  | string
  | null
  | undefined
  | readonly (string | null)[];

export type AvailabilityRouteQuery = Record<string, AvailabilityQueryValue>;

export interface LogicalAvailabilityRouteState {
  logicalModelId: number | null;
  apiKeyId: number | null;
}

export function parseAvailabilityQueryId(value: AvailabilityQueryValue): number | null {
  if (typeof value !== "string" || !/^[1-9]\d*$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) ? parsed : null;
}

export function parseLogicalAvailabilityRoute(
  query: AvailabilityRouteQuery,
): LogicalAvailabilityRouteState {
  return {
    logicalModelId: parseAvailabilityQueryId(query[LOGICAL_MODEL_ID_QUERY]),
    apiKeyId: parseAvailabilityQueryId(query[API_KEY_ID_QUERY]),
  };
}

export function buildOpenLogicalAvailabilityQuery(
  query: AvailabilityRouteQuery,
  logicalModelId: number,
): AvailabilityRouteQuery {
  const next: AvailabilityRouteQuery = {
    ...query,
    [LOGICAL_MODEL_ID_QUERY]: String(logicalModelId),
  };
  delete next[API_KEY_ID_QUERY];
  return next;
}

export function buildLogicalAvailabilityApiKeyQuery(
  query: AvailabilityRouteQuery,
  apiKeyId: number | null,
): AvailabilityRouteQuery {
  const next = { ...query };
  if (apiKeyId === null) delete next[API_KEY_ID_QUERY];
  else next[API_KEY_ID_QUERY] = String(apiKeyId);
  return next;
}

export function buildClosedLogicalAvailabilityQuery(
  query: AvailabilityRouteQuery,
): AvailabilityRouteQuery {
  const next = { ...query };
  delete next[LOGICAL_MODEL_ID_QUERY];
  delete next[API_KEY_ID_QUERY];
  return next;
}
