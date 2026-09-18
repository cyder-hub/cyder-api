import type {
  LogicalPublicNameDiagnostic,
  LogicalPublicNameImpact,
} from "@/services/types";
import type { DeepReadonly } from "vue";

export type PublicNameMutationClass =
  | "FAMILY_UNCHANGED"
  | "PURE_ADDITION"
  | "DESTRUCTIVE";

export interface PublicNameImpactSummary {
  classification: PublicNameMutationClass;
  addedCount: number;
  removedCount: number;
  retainedCount: number;
  affectedLogicalModelCount: number;
  affectedProviderCount: number;
  affectedVariantCount: number;
  diagnosticCount: number;
}

export function classifyPublicNameImpact(
  impact: DeepReadonly<LogicalPublicNameImpact>,
): PublicNameMutationClass {
  if (impact.removed_entries.length > 0) return "DESTRUCTIVE";
  if (impact.added_entries.length > 0) return "PURE_ADDITION";
  return "FAMILY_UNCHANGED";
}

export function summarizePublicNameImpact(
  impact: DeepReadonly<LogicalPublicNameImpact>,
): PublicNameImpactSummary {
  return {
    classification: classifyPublicNameImpact(impact),
    addedCount: impact.added_entries.length,
    removedCount: impact.removed_entries.length,
    retainedCount: impact.retained_entries.length,
    affectedLogicalModelCount: impact.root.affected_logical_model_ids.length,
    affectedProviderCount: impact.root.affected_provider_ids.length,
    affectedVariantCount: impact.root.affected_variant_ids.length,
    diagnosticCount: impact.diagnostics_after.length,
  };
}

export function publicNameDiagnosticIdentity(
  diagnostic: DeepReadonly<LogicalPublicNameDiagnostic>,
): string {
  const { key } = diagnostic;
  return [
    key.kind,
    key.public_name ?? "-",
    key.logical_model_ids.join(","),
    key.suffixes.map((suffix) => suffix ?? "-").join(","),
    key.provider_ids.join(","),
    key.variant_ids.join(","),
  ].join(":");
}
