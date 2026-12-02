import type { DiagnosticEntryKind, ModelDiagnosticPlanItem } from "@/services/types";

export type DiagnosticTargetKind = "model" | "credential";

export interface DiagnosticTargetBinding {
  kind: DiagnosticTargetKind;
  id: number;
  api: string;
  credential: string;
  caseId?: string;
}

const targetKey = (kind: DiagnosticTargetKind, id: number) => `${kind}:${id}`;

export const diagnosticPlanTargetId = (
  item: ModelDiagnosticPlanItem,
  entryKind: DiagnosticEntryKind,
): number | null => {
  if (entryKind === "CREDENTIAL_QUICK" || entryKind === "ALL_CREDENTIALS") {
    return item.provider_credential_id;
  }
  return item.hosted_tool_model_id ?? item.model_id;
};

export class LatestDiagnosticTargetBindings {
  private readonly byItem = new Map<string, DiagnosticTargetBinding>();
  private readonly latestItemByTarget = new Map<string, string>();

  clear(): void {
    this.byItem.clear();
    this.latestItemByTarget.clear();
  }

  supersede(kind: DiagnosticTargetKind, id: number): void {
    const key = targetKey(kind, id);
    const previousItem = this.latestItemByTarget.get(key);
    if (previousItem) this.byItem.delete(previousItem);
    this.latestItemByTarget.delete(key);
  }

  bind(itemKey: string, binding: DiagnosticTargetBinding): void {
    this.supersede(binding.kind, binding.id);
    this.byItem.set(itemKey, binding);
    this.latestItemByTarget.set(targetKey(binding.kind, binding.id), itemKey);
  }

  current(itemKey: string): DiagnosticTargetBinding | undefined {
    const binding = this.byItem.get(itemKey);
    if (!binding) return undefined;
    return this.latestItemByTarget.get(targetKey(binding.kind, binding.id)) === itemKey
      ? binding
      : undefined;
  }
}
