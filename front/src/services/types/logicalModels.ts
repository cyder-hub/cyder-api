import type { ModelKind } from "./models";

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
  name: string;
  description: string | null;
  is_enabled: boolean;
  expected_revision: number;
}
