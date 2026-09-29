import type { ModelCapability, ModelOperation } from "./models";
import type {
  LogicalPublicNameRegistry,
} from "./publicNames";

export type LogicalCapabilityPolicy =
  | { mode: "FOLLOW_TARGET" }
  | { mode: "ALLOW_ONLY"; capabilities: ModelCapability[] };

export interface LogicalModelOperation {
  operation: ModelOperation;
  executable: boolean;
}

export interface LogicalModelDetail {
  id: number;
  version_id: number;
  revision: number;
  public_name: string;
  description: string | null;
  target_model_id: number;
  is_enabled: boolean;
  capability_policy: LogicalCapabilityPolicy;
  effective_capabilities: ModelCapability[];
  operations: LogicalModelOperation[];
}

export interface LogicalModelListQuery {
  q?: string;
  is_enabled?: boolean;
  target_model_id?: number;
}

export interface CreateLogicalModelPayload {
  public_name: string;
  description: string | null;
  target_model_id: number;
  is_enabled: boolean;
  capability_policy: LogicalCapabilityPolicy;
}

export interface UpdateLogicalModelPayload extends CreateLogicalModelPayload {
  expected_revision: number;
}

export type LogicalPublicNameRegistryReport = LogicalPublicNameRegistry;

export interface LogicalModelAvailabilityData {
  logical_model: LogicalModelDetail;
  api_key_id: number | null;
  api_key_active: boolean | null;
  group_access_allowed: boolean | null;
}
