import type { BillingScene, CapabilityModelView, ModelBatchRequest, ModelBatchResult } from "@/services/types";

export type BatchModel = Pick<CapabilityModelView, "id" | "provider_id" | "revision" | "public_name" | "is_enabled" | "direct_access_enabled" | "capabilities" | "billing_profiles">;
export type BatchSwitch = "KEEP" | "ON" | "OFF";
export interface BatchDraft { kind: "MODEL_STATE" | "ACCOUNTING"; scene: BillingScene | null; enabled: BatchSwitch; direct: BatchSwitch; wallet: BatchSwitch; cost: BatchSwitch }
export const MAX_BATCH_SELECTION = 100;
export const BATCH_SCENES: BillingScene[] = ["CONVERSATION", "IMAGE_GENERATION", "IMAGE_EDIT", "EMBEDDING", "RERANK", "COUNT_TOKENS", "HOSTED_IMAGE_TOOL"];
export const defaultBatchDraft = (): BatchDraft => ({ kind: "MODEL_STATE", scene: null, enabled: "KEEP", direct: "KEEP", wallet: "KEEP", cost: "KEEP" });

export function pruneBatchSelection(selected: Set<number>, shown: { id: number }[]): Set<number> {
  const visible = new Set(shown.map(model => model.id));
  return new Set([...selected].filter(id => visible.has(id)));
}
export function toggleBatchSelection(selected: Set<number>, id: number, checked: boolean) {
  const next = new Set(selected);
  if (!checked) next.delete(id);
  else if (next.size >= MAX_BATCH_SELECTION && !next.has(id)) return { selected: next, limit: true };
  else next.add(id);
  return { selected: next, limit: false };
}
export function selectBatchPage(selected: Set<number>, shown: { id: number }[], checked: boolean) {
  const next = new Set(selected);
  for (const model of shown) { if (checked) next.add(model.id); else next.delete(model.id); }
  return next.size <= MAX_BATCH_SELECTION ? { selected: next, limit: false } : { selected: new Set(selected), limit: true };
}
function switches(values: Record<string, BatchSwitch>): Record<string, boolean> {
  return Object.fromEntries(Object.entries(values).filter(([,value]) => value !== "KEEP").map(([key,value]) => [key,value === "ON"]));
}
export function buildBatchRequest(models: BatchModel[], draft: BatchDraft, settled = new Set<number>()): ModelBatchRequest | null {
  const active = models.filter(model => !settled.has(model.id));
  if (active.length === 0 || active.length > MAX_BATCH_SELECTION || new Set(active.map(model => model.id)).size !== active.length) return null;
  const targets = active.map(model => ({ model_id: model.id, expected_revision: model.revision }));
  if (draft.kind === "MODEL_STATE") {
    const patch = switches({ is_enabled: draft.enabled, direct_access_enabled: draft.direct });
    return Object.keys(patch).length ? { kind: "MODEL_STATE", targets, patch } : null;
  }
  if (!draft.scene) return null;
  const scene = draft.scene;
  const patch = switches({ wallet_debit_enabled: draft.wallet, cost_included: draft.cost });
  return Object.keys(patch).length ? { kind: "ACCOUNTING", scene, targets: active.map(model => ({ model_id: model.id, expected_revision: model.revision, expected_profile_revision: model.billing_profiles.find(profile => profile.scene === scene)?.revision ?? 0 })), patch } : null;
}
export function batchModelsFingerprint(models: BatchModel[]): string {
  return JSON.stringify(models.map(model => ({ id:model.id,public_name:model.public_name,revision:model.revision,provider_id:model.provider_id,is_enabled:model.is_enabled,direct_access_enabled:model.direct_access_enabled,capabilities:model.capabilities,billing_profiles:model.billing_profiles })));
}
export function settledBatchIds(results: ModelBatchResult[]): Set<number> { return new Set(results.filter(result => result.status !== "FAILED").map(result => result.model_id)); }
export function mergeBatchResults(previous: ModelBatchResult[], incoming: ModelBatchResult[]): ModelBatchResult[] {
  const results = new Map(previous.map(result => [result.model_id,result]));
  for (const result of incoming) { if (!results.has(result.model_id) || results.get(result.model_id)!.status === "FAILED") results.set(result.model_id,result); }
  return [...results.values()];
}
export function canAcceptBatch(serial: number, open: boolean, context: string, ticket: {serial:number; context:string}): boolean { return open && serial === ticket.serial && context === ticket.context; }
