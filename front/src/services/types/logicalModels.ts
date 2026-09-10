import type { ModelKind } from "./models";
import type {
  LogicalPublicNameMutationPreview,
  LogicalPublicNameRegistry,
} from "./publicNames";

export interface LogicalModelResource {
  id: number;
  current_version_id: number;
  public_name: string;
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
  public_name: string;
  upstream_model_name: string;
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
  public_name: string;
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
  public_name: string;
  expected_revision: number;
}

export interface RenameLogicalModelApplyPayload
  extends RenameLogicalModelPreviewPayload {
  contract_version: 1;
  state_fingerprint: string;
}

export type LogicalPublicNameRegistryReport = LogicalPublicNameRegistry;
export type LogicalModelRenamePreview = LogicalPublicNameMutationPreview;

export type AvailabilityDownstreamProtocol =
  | "OPENAI"
  | "RESPONSES"
  | "ANTHROPIC"
  | "GEMINI";

export type AvailabilityOperation =
  | "GENERATION"
  | "EMBEDDING"
  | "RERANK"
  | "COUNT_TOKENS";

export type AvailabilityStage =
  | "LOGICAL_MODEL_STATE"
  | "API_KEY_STATE"
  | "LOGICAL_ACL"
  | "TARGET_RESOLUTION"
  | "OPERATION_CAPABILITY"
  | "SOURCE_SELECTION"
  | "UPSTREAM_OPERATION"
  | "PROTOCOL_BRIDGE"
  | "REQUEST_PATCH";

export type AvailabilityStageStatus =
  | "PASSED"
  | "BLOCKED"
  | "NOT_EVALUATED"
  | "NOT_APPLICABLE";

export type AvailabilityReasonCode =
  | "LOGICAL_MODEL_ENABLED"
  | "LOGICAL_MODEL_DISABLED"
  | "API_KEY_NOT_SELECTED"
  | "API_KEY_ACTIVE"
  | "API_KEY_DISABLED"
  | "API_KEY_EXPIRED"
  | "LOGICAL_ACL_NOT_EVALUATED"
  | "LOGICAL_ACL_ALLOWED_BY_RULE"
  | "LOGICAL_ACL_DENIED_BY_RULE"
  | "LOGICAL_ACL_ALLOWED_BY_DEFAULT"
  | "LOGICAL_ACL_DENIED_BY_DEFAULT"
  | "TARGET_RESOLVED"
  | "TARGET_PROVIDER_MISSING"
  | "TARGET_PROVIDER_DISABLED"
  | "TARGET_MODEL_MISSING"
  | "TARGET_MODEL_DISABLED"
  | "TARGET_KIND_INVARIANT"
  | "OPERATION_SUPPORTED"
  | "OPERATION_MODEL_KIND_MISMATCH"
  | "SUFFIX_OPERATION_NOT_APPLICABLE"
  | "SOURCE_SELECTED"
  | "SOURCE_SELECTION_UNAVAILABLE"
  | "SOURCE_SELECTION_INVARIANT"
  | "UPSTREAM_OPERATION_SUPPORTED"
  | "UPSTREAM_OPERATION_UNSUPPORTED"
  | "UPSTREAM_PROFILE_INVARIANT"
  | "PROTOCOL_BRIDGE_SUPPORTED"
  | "PROTOCOL_BRIDGE_UNSUPPORTED"
  | "PATCH_PLAN_EXECUTABLE"
  | "PATCH_SUFFIX_UNAVAILABLE"
  | "PATCH_CONFIGURATION_CONFLICT"
  | "PATCH_CONFIGURATION_INVALID"
  | "REQUEST_INPUT_REQUIRED"
  | "PREREQUISITE_BLOCKED";

export interface AvailabilityStageDecision {
  stage: AvailabilityStage;
  status: AvailabilityStageStatus;
  reason_code: AvailabilityReasonCode;
}

export type AvailabilityCellConclusion =
  | "EXECUTABLE"
  | "BLOCKED"
  | "NOT_APPLICABLE";

export interface AvailabilitySelectedSource {
  id: number;
  profile_type:
    | "OPENAI"
    | "OPENAI_COMPATIBLE"
    | "GEMINI"
    | "VERTEX"
    | "ANTHROPIC"
    | "RESPONSES"
    | "GEMINI_OPENAI";
  upstream_protocol: AvailabilityDownstreamProtocol;
  selection_reason:
    | "PROTOCOL_MATCH"
    | "PROVIDER_DEFAULT_TRANSFORM"
    | "MODEL_DEFAULT_TRANSFORM";
}

export interface AvailabilityCell {
  key: {
    downstream_protocol: AvailabilityDownstreamProtocol;
    operation: AvailabilityOperation;
  };
  conclusion: AvailabilityCellConclusion;
  trace: AvailabilityStageDecision[];
  primary_blocker: AvailabilityStageDecision | null;
  plan_executable: boolean;
  directory_visible: boolean;
  request_usable: boolean | null;
  request_directory_visible: boolean | null;
  selected_source: AvailabilitySelectedSource | null;
}

export interface AvailabilityLogicalModelSnapshot {
  id: number;
  name: string;
  model_kind: ModelKind;
  target_model_id: number;
  is_enabled: boolean;
  revision: number;
}

export interface AvailabilityTargetProvider {
  id: number;
  provider_key: string;
  name: string;
  is_enabled: boolean;
}

export interface AvailabilityTargetModel {
  id: number;
  provider_id: number;
  public_name: string;
  upstream_model_name: string | null;
  model_kind: ModelKind;
  is_enabled: boolean;
  direct_access_enabled: boolean;
}

export interface AvailabilityTargetSnapshot {
  target_model_id: number;
  provider: AvailabilityTargetProvider | null;
  model: AvailabilityTargetModel | null;
}

export interface AvailabilityApiKeySnapshot {
  id: number;
  name: string;
  state: "ACTIVE" | "DISABLED" | "EXPIRED";
  is_enabled: boolean;
  expires_at: number | null;
  acl: {
    effect: "ALLOW" | "DENY";
    origin: "RULE" | "DEFAULT";
    matched_rule: {
      id: number;
      scope: "PROVIDER" | "MODEL" | "LOGICAL_MODEL";
    } | null;
  };
}

export interface AvailabilityPublicName {
  public_name: string;
  base_name: string;
  suffix: string | null;
  cells: AvailabilityCell[];
}

export interface LogicalModelAvailabilityData {
  evaluated_at: number;
  logical_model: AvailabilityLogicalModelSnapshot;
  target: AvailabilityTargetSnapshot;
  api_key: AvailabilityApiKeySnapshot | null;
  public_names: AvailabilityPublicName[];
}
