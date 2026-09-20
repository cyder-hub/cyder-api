import type { ApiRequestContractId } from "./requestPatch";
import type { ChannelType } from "./providers";

export const PUBLIC_NAME_CONTRACT_VERSION = 2 as const;
export type PublicNameContractVersion = typeof PUBLIC_NAME_CONTRACT_VERSION;
export type LogicalPublicNameProvenanceKind = "provider_suffix" | "model_suffix";
export type LogicalPublicNameDiagnosticKind =
  | "invalid_base_name"
  | "invalid_suffix"
  | "invalid_public_name"
  | "public_name_conflict"
  | "missing_target_model"
  | "missing_provider"
  | "invalid_patch_scope"
  | "duplicate_patch_scope";
export type LogicalPublicNameImpactOperation =
  | "LOGICAL_RENAME"
  | "TARGET_SWITCH"
  | "LOGICAL_DELETE"
  | "MODEL_DELETE"
  | "PROVIDER_DELETE"
  | "PROVIDER_CHANNEL_UPDATE"
  | "PATCH_VARIANT_UPDATE"
  | "PATCH_VARIANT_DELETE";
export type LogicalPublicNameImpactRootKind =
  | "LOGICAL_MODEL"
  | "MODEL"
  | "PROVIDER"
  | "PATCH_VARIANT";

export interface LogicalPublicNameProvenance {
  provider_id: number;
  request_contract: ApiRequestContractId;
  variant_id: number;
  kind: LogicalPublicNameProvenanceKind;
}

export interface LogicalPublicNameEntry {
  public_name: string;
  logical_model_id: number;
  base_name: string;
  suffix: string | null;
  provenance: LogicalPublicNameProvenance[];
}

export interface LogicalPublicNameFamily {
  logical_model_id: number;
  base_name: string;
  provider_id: number | null;
  declared_request_contracts: ApiRequestContractId[];
  entries: LogicalPublicNameEntry[];
}

export interface LogicalPublicNameDiagnosticKey {
  kind: LogicalPublicNameDiagnosticKind;
  public_name: string | null;
  logical_model_ids: number[];
  suffixes: Array<string | null>;
  provider_ids: number[];
  variant_ids: number[];
}

export interface LogicalPublicNameDiagnostic {
  key: LogicalPublicNameDiagnosticKey;
  reason: object;
}

export interface LogicalPublicNameRegistry {
  families: LogicalPublicNameFamily[];
  entries: LogicalPublicNameEntry[];
  diagnostics: LogicalPublicNameDiagnostic[];
}

export interface LogicalPublicNameImpactRoot {
  kind: LogicalPublicNameImpactRootKind;
  id: number;
  affected_logical_model_ids: number[];
  affected_provider_ids: number[];
  affected_variant_ids: number[];
}

export type LogicalPublicNameImpactPrecondition =
  | {
      kind: "LOGICAL_MODEL";
      id: number;
      name: string;
      target_model_id: number;
      revision: number;
      updated_at: number;
      deleted: boolean;
    }
  | {
      kind: "TARGET_MODEL";
      id: number;
      provider_id: number;
      current_version_id: number;
      revision: number;
      updated_at: number;
      deleted: boolean;
    }
  | {
      kind: "PROVIDER";
      id: number;
      current_version_id: number;
      channel_type: ChannelType;
      revision: number;
      updated_at: number;
      deleted: boolean;
    }
  | {
      kind: "PATCH_VARIANT";
      id: number;
      current_version_id: number;
      provider_id: number;
      request_contract: ApiRequestContractId;
      revision: number;
      model_id: number | null;
      suffix: string | null;
      enabled: boolean;
      updated_at: number;
      deleted: boolean;
    };

export interface LogicalPublicNameImpact {
  contract_version: PublicNameContractVersion;
  operation: LogicalPublicNameImpactOperation;
  root: LogicalPublicNameImpactRoot;
  preconditions: LogicalPublicNameImpactPrecondition[];
  before_families: LogicalPublicNameFamily[];
  after_families: LogicalPublicNameFamily[];
  added_entries: LogicalPublicNameEntry[];
  removed_entries: LogicalPublicNameEntry[];
  retained_entries: LogicalPublicNameEntry[];
  diagnostics_before: LogicalPublicNameDiagnostic[];
  diagnostics_after: LogicalPublicNameDiagnostic[];
}

export interface LogicalPublicNameMutationPreview {
  impact: LogicalPublicNameImpact;
  state_fingerprint: string;
}

export interface LogicalPublicNameConflictOwner {
  logical_model_id: number;
  base_name: string;
}

export interface ManagerCommitReceipt {
  resource_kind: string;
  resource_id: number;
  revision: number | null;
}

export type PublicNameRuntimeSyncResource =
  | { type: "LOGICAL_MODEL"; id: number; revision: number }
  | { type: "MODEL" | "PROVIDER" | "REQUEST_PATCH"; receipt: ManagerCommitReceipt };

export type ManagerRuntimeSyncResource = PublicNameRuntimeSyncResource;
