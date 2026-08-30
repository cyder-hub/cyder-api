import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import type {
  CreateLogicalModelPayload,
  LogicalModelDetail,
  LogicalModelListQuery,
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
