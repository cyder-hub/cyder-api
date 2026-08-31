import type { ModelKind } from "./models";
import type {
  LogicalPublicNameMutationPreview,
  LogicalPublicNameRegistry,
} from "./publicNames";

export interface LogicalModelResource {
  id: number;
  name: string;
  description: string | null;
  model_kind: ModelKind;
  target_model_id: number;
  is_enabled: boolean;
  revision: number;
  deleted_at: number | null;
  created_at: number;
  updated_at: number;
}

export interface LogicalTargetProvider {
  id: number;
  provider_key: string;
  name: string;
  is_enabled: boolean;
}

export interface LogicalTargetModel {
  id: number;
  provider_id: number;
  model_name: string;
  real_model_name: string | null;
  model_kind: ModelKind;
  is_enabled: boolean;
  provider: LogicalTargetProvider;
}

export interface LogicalModelDetail {
  logical_model: LogicalModelResource;
  target: LogicalTargetModel;
}

export interface LogicalModelListQuery {
  q?: string;
  is_enabled?: boolean;
  model_kind?: ModelKind;
  target_model_id?: number;
}

export interface CreateLogicalModelPayload {
  name: string;
  description: string | null;
  target_model_id: number;
  is_enabled: boolean;
}

export interface UpdateLogicalModelPayload {
  description: string | null;
  is_enabled: boolean;
  expected_revision: number;
}

export interface RenameLogicalModelPreviewPayload {
  name: string;
  expected_revision: number;
}

export interface RenameLogicalModelApplyPayload
  extends RenameLogicalModelPreviewPayload {
  contract_version: 1;
  state_fingerprint: string;
}

export type LogicalPublicNameRegistryReport = LogicalPublicNameRegistry;
export type LogicalModelRenamePreview = LogicalPublicNameMutationPreview;
