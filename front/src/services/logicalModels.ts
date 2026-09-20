import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CreateLogicalModelPayload,
  LogicalModelDetail,
  LogicalModelAvailabilityData,
  LogicalModelListQuery,
  LogicalPublicNameRegistryReport,
  UpdateLogicalModelPayload,
} from "./types";

const LOGICAL_MODEL_BASE = "/ai/manager/api/logical_model";

export function buildLogicalModelListQuery(
  query: LogicalModelListQuery = {},
): string {
  return buildFilteredQueryString(query);
}

export function getLogicalModelList(
  query: LogicalModelListQuery = {},
): Promise<LogicalModelDetail[]> {
  const queryString = buildLogicalModelListQuery(query);
  const url = queryString
    ? `${LOGICAL_MODEL_BASE}/list?${queryString}`
    : `${LOGICAL_MODEL_BASE}/list`;
  return request.get(url);
}

export function getLogicalModel(id: number): Promise<LogicalModelDetail> {
  return request.get(`${LOGICAL_MODEL_BASE}/${id}`);
}

export function getLogicalModelAvailability(
  id: number,
  apiKeyId: number | null = null,
): Promise<LogicalModelAvailabilityData> {
  return request.get(`${LOGICAL_MODEL_BASE}/${id}/availability`, {
    params: apiKeyId === null ? undefined : { api_key_id: apiKeyId },
  });
}

export function getLogicalPublicNameRegistry(): Promise<LogicalPublicNameRegistryReport> {
  return request.get(`${LOGICAL_MODEL_BASE}/public-name-registry`);
}

export function createLogicalModel(
  payload: CreateLogicalModelPayload,
): Promise<LogicalModelDetail> {
  return request.post(LOGICAL_MODEL_BASE, payload);
}

export function updateLogicalModel(
  id: number,
  payload: UpdateLogicalModelPayload,
): Promise<LogicalModelDetail> {
  return request.put(`${LOGICAL_MODEL_BASE}/${id}`, payload);
}

export function deleteLogicalModel(id: number, expectedRevision: number): Promise<void> {
  return request.delete(`${LOGICAL_MODEL_BASE}/${id}`, {
    data: { expected_revision: expectedRevision },
  });
}
