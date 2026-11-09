import type { ApiRequestContractId } from "./requestPatch";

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

export interface LogicalPublicNameConflictOwner {
  logical_model_id: number;
  base_name: string;
}

export interface ManagerCommitReceipt {
  resource_kind: string;
  resource_id: number;
  revision: number | null;
}

export type ManagerRuntimeSyncResource =
  | { type: "LOGICAL_MODEL"; id: number; revision: number }
  | { type: "MODEL" | "PROVIDER" | "REQUEST_PATCH"; receipt: ManagerCommitReceipt };
