import { request } from "./http";
import { buildFilteredQueryString } from "./query";
import { expectedTargetSwitchRevision } from "../composables/lifecycleTargetSwitch";
import type {
  CreateLogicalModelPayload,
  LogicalModelDetail,
  LogicalModelAvailabilityData,
  LogicalModelListQuery,
  LogicalModelRenamePreview,
  LogicalPublicNameRegistryReport,
  RenameLogicalModelApplyPayload,
  RenameLogicalModelPreviewPayload,
  LifecycleApplyPayload,
  LifecycleApplyResult,
  LifecyclePreviewData,
  TargetSwitchApplyPayload,
  TargetSwitchPreviewPayload,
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

export function previewLogicalModelRename(
  id: number,
  payload: RenameLogicalModelPreviewPayload,
): Promise<LogicalModelRenamePreview> {
  return request.post(`${LOGICAL_MODEL_BASE}/${id}/rename/preview`, payload);
}

export function applyLogicalModelRename(
  id: number,
  payload: RenameLogicalModelApplyPayload,
): Promise<LogicalModelDetail> {
  return request.post(`${LOGICAL_MODEL_BASE}/${id}/rename/apply`, payload);
}

export function previewLogicalModelTargetSwitch(
  id: number,
  payload: TargetSwitchPreviewPayload,
): Promise<LifecyclePreviewData> {
  return request.post(
    `${LOGICAL_MODEL_BASE}/${id}/target-switch/preview`,
    payload,
  );
}

export function applyLogicalModelTargetSwitch(
  id: number,
  payload: TargetSwitchApplyPayload,
): Promise<LifecycleApplyResult> {
  return request.post(
    `${LOGICAL_MODEL_BASE}/${id}/target-switch/apply`,
    payload,
  );
}

export async function previewCurrentLogicalModelTargetSwitch(
  id: number,
  targetModelId: number,
): Promise<LifecyclePreviewData> {
  const current = await getLogicalModel(id);
  return previewLogicalModelTargetSwitch(id, {
    target_model_id: targetModelId,
    expected_revision: current.logical_model.revision,
  });
}

export function applyPreviewedLogicalModelTargetSwitch(
  id: number,
  targetModelId: number,
  preview: LifecyclePreviewData,
): Promise<LifecycleApplyResult> {
  return applyLogicalModelTargetSwitch(id, {
    target_model_id: targetModelId,
    expected_revision: expectedTargetSwitchRevision(preview, id),
    contract_version: preview.projection.contract_version,
    state_fingerprint: preview.state_fingerprint,
  });
}

export function previewLogicalModelDeletion(
  id: number,
): Promise<LifecyclePreviewData> {
  return request.post(`${LOGICAL_MODEL_BASE}/${id}/deletion/preview`, {});
}

export function applyLogicalModelDeletion(
  id: number,
  payload: LifecycleApplyPayload,
): Promise<LifecycleApplyResult> {
  return request.post(
    `${LOGICAL_MODEL_BASE}/${id}/deletion/apply`,
    payload,
  );
}
