export const PUBLIC_NAME_CONTRACT_VERSION = 1 as const;

export type PublicNameContractVersion = typeof PUBLIC_NAME_CONTRACT_VERSION;
export type LogicalPublicNameProvenanceKind = "source_suffix" | "model_suffix";
export type LogicalPublicNameDiagnosticKind =
  | "invalid_base_name"
  | "invalid_source_selection_mode"
  | "invalid_suffix"
  | "invalid_public_name"
  | "public_name_conflict"
  | "missing_target_model"
  | "missing_declared_source"
  | "invalid_source_binding";
export type LogicalPublicNameImpactOperation =
  | "LOGICAL_RENAME"
  | "TARGET_SWITCH"
  | "LOGICAL_DELETE"
  | "MODEL_DELETE"
  | "PROVIDER_DELETE"
  | "MODEL_SOURCE_CONFIG_REPLACE"
  | "PATCH_VARIANT_UPDATE"
  | "PATCH_VARIANT_DELETE"
  | "SOURCE_DELETE";
export type LogicalPublicNameImpactRootKind =
  | "LOGICAL_MODEL"
  | "MODEL"
  | "PROVIDER"
  | "PATCH_VARIANT"
  | "SOURCE";

export interface LogicalPublicNameProvenance {
  source_id: number;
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
  declared_source_ids: number[];
  entries: LogicalPublicNameEntry[];
}

export interface LogicalPublicNameDiagnosticKey {
  kind: LogicalPublicNameDiagnosticKind;
  public_name: string | null;
  logical_model_ids: number[];
  suffixes: Array<string | null>;
  source_ids: number[];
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
  affected_source_ids: number[];
  affected_variant_ids: number[];
}

export interface LogicalPublicNameImpactPrecondition {
  kind:
    | "LOGICAL_MODEL"
    | "TARGET_MODEL"
    | "PROVIDER"
    | "SOURCE"
    | "MODEL_SOURCE_BINDING"
    | "PATCH_VARIANT";
  id?: number;
  model_id?: number | null;
  source_id?: number;
  provider_id?: number;
  name?: string;
  target_model_id?: number;
  source_selection_mode?: string;
  suffix?: string | null;
  revision?: number;
  updated_at?: number;
  enabled?: boolean;
  is_default?: boolean;
  deleted?: boolean;
}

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
