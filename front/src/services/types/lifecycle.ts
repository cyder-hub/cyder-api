import type { ModelKind } from "./models";
import type { LogicalModelResource } from "./logicalModels";
import type {
  LogicalPublicNameImpact,
  PublicNameRuntimeSyncResource,
} from "./publicNames";

export const LIFECYCLE_CONTRACT_VERSION = 2 as const;

export type LifecycleContractVersion = typeof LIFECYCLE_CONTRACT_VERSION;
export type LifecycleRootKind = "LOGICAL_MODEL" | "MODEL" | "PROVIDER";
export type LifecycleOperation =
  | "QUICK_PUBLISH"
  | "TARGET_SWITCH"
  | "DELETE_LOGICAL_MODEL"
  | "DELETE_MODEL"
  | "DELETE_PROVIDER";
export type LifecycleApplyOperation = Exclude<
  LifecycleOperation,
  "QUICK_PUBLISH"
>;
export type LifecycleFingerprint = string;

export interface LifecycleRoot {
  kind: LifecycleRootKind;
  id: number;
}

export interface LifecycleTargetTransition {
  logical_model_id: number;
  current_target_model_id: number;
  requested_target_model_id: number;
  expected_revision: number;
}

export interface LifecycleProviderState {
  id: number;
  provider_key: string;
  provider_name: string;
  is_enabled: boolean;
  updated_at: number;
  deleted_at: number | null;
}

export interface LifecyclePhysicalModelState {
  id: number;
  provider_id: number;
  model_name: string;
  model_kind: ModelKind;
  is_enabled: boolean;
  is_direct_access_enabled: boolean;
  updated_at: number;
  deleted_at: number | null;
}

export interface LifecycleLogicalModelState {
  id: number;
  name: string;
  model_kind: ModelKind;
  target_model_id: number;
  is_enabled: boolean;
  revision: number;
  updated_at: number;
  deleted_at: number | null;
}

export interface LifecycleApiKeyState {
  id: number;
  name: string;
  is_enabled: boolean;
  updated_at: number;
  deleted_at: number | null;
}

export interface LifecycleAclRuleState {
  id: number;
  api_key_id: number;
  logical_model_id: number;
  is_enabled: boolean;
  updated_at: number;
  deleted_at: number | null;
}

export type LifecycleDependentKind =
  | "PROVIDER_SOURCE"
  | "PROVIDER_CREDENTIAL"
  | "REQUEST_PATCH_VARIANT"
  | "REQUEST_PATCH_RULE"
  | "MODEL_RATE_CARD_REFERENCE";

export interface LifecycleDependentState {
  kind: LifecycleDependentKind;
  id: number;
  owner_id: number;
  related_id: number | null;
  revision: number | null;
  is_enabled: boolean | null;
  updated_at: number;
  deleted_at: number | null;
}

export interface LifecycleProjection {
  contract_version: LifecycleContractVersion;
  operation: LifecycleOperation;
  root: LifecycleRoot;
  target_transition: LifecycleTargetTransition | null;
  providers: LifecycleProviderState[];
  physical_models: LifecyclePhysicalModelState[];
  logical_models: LifecycleLogicalModelState[];
  api_keys: LifecycleApiKeyState[];
  acl_rules: LifecycleAclRuleState[];
  dependents: LifecycleDependentState[];
  public_name_impact: LogicalPublicNameImpact;
}

export interface LifecyclePreviewData {
  projection: LifecycleProjection;
  state_fingerprint: LifecycleFingerprint;
  requires_expanded_confirmation: boolean;
}

export interface QuickPublishPayload {
  name?: string;
}

export type QuickPublishResult =
  | {
      outcome: "CREATED";
      logical_model: LogicalModelResource;
    }
  | {
      outcome: "UNCHANGED";
      logical_model: LogicalModelResource;
    }
  | {
      outcome: "SWITCH_REQUIRES_CONFIRMATION";
      logical_model: LogicalModelResource;
      preview: LifecyclePreviewData;
    };

export interface TargetSwitchPreviewPayload {
  target_model_id: number;
  expected_revision: number;
}

export interface TargetSwitchApplyPayload extends TargetSwitchPreviewPayload {
  contract_version: LifecycleContractVersion;
  state_fingerprint: LifecycleFingerprint;
}

export interface LifecycleApplyPayload {
  contract_version: LifecycleContractVersion;
  state_fingerprint: LifecycleFingerprint;
}

export interface LifecycleApplyReceipt {
  operation: LifecycleApplyOperation;
  root: LifecycleRoot;
  affected_provider_ids: number[];
  affected_model_ids: number[];
  affected_logical_model_ids: number[];
  affected_acl_rule_ids: number[];
  affected_api_key_ids: number[];
  resulting_logical_revision: number | null;
  committed_at: number;
}

export interface LifecycleApplyResult {
  receipt: LifecycleApplyReceipt;
  changed: boolean;
  logical_model: LogicalModelResource | null;
}

export interface QuickPublishCommitReceipt {
  kind: "QUICK_PUBLISH";
  logical_model_id: number;
  revision: number;
  committed_at: number;
}

export interface LifecycleCommitReceipt extends LifecycleApplyReceipt {
  kind: "LIFECYCLE";
}

export type LifecycleRuntimeSyncFailure =
  | {
      component: "MODELS_CATALOG";
      stage: "INVALIDATE" | "LOAD" | "PUBLISH";
    }
  | {
      component: "API_KEY_ACL";
      api_key_id: number;
      stage: "INVALIDATE" | "LOAD" | "PUBLISH";
    };

export interface LifecycleRuntimeSyncResource {
  type: "LIFECYCLE";
  receipt: QuickPublishCommitReceipt | LifecycleCommitReceipt;
  failures: LifecycleRuntimeSyncFailure[];
}

export type ManagerRuntimeSyncResource =
  | LifecycleRuntimeSyncResource
  | PublicNameRuntimeSyncResource;
