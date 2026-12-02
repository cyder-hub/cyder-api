import type { ChannelDefinition, ChannelCredentialForm, ProviderCredentialSummary, ModelDiscoveryEntry, ModelDiscoveryResponse, ImportModelResult } from "@/services/types";
import { buildEnabledApiKeyOptions } from "./providerCheckViewModel.ts";

export const MAX_DISCOVERY_SELECTION = 100;

export function canReadModelDirectory(definition: Pick<ChannelDefinition, "model_discovery"> | null | undefined, options: { value: string }[], credential: string | null): boolean {
  return !!definition?.model_discovery.supported && (definition.model_discovery.public_catalog || options.some(option => option.value === credential));
}


export function discoveryCredentialOptions(keys: ProviderCredentialSummary[], form: ChannelCredentialForm) {
  const mapped = keys.map(key => ({ ...key, checkStatus: "unchecked" as const }));
  return buildEnabledApiKeyOptions(mapped, form, key => key.description || key.key_mask)
    .map(option => ({ value: String(keys[option.value]!.id), label: option.label }));
}

export function selectableDiscoveryEntry(result: ModelDiscoveryResponse | null, entry: ModelDiscoveryEntry, settled = new Set<string>()): boolean {
  return result?.completeness === "COMPLETE" && entry.issue === null && entry.existing_model_id === null && !entry.public_name_conflict && !settled.has(entry.id);
}

export function discoveryRows(result: ModelDiscoveryResponse | null, search: string, unmatchedOnly: boolean): ModelDiscoveryEntry[] {
  const query = search.trim().toLocaleLowerCase();
  return (result?.models ?? []).filter(entry => (!unmatchedOnly || entry.existing_model_id === null) && (!query || entry.id.toLocaleLowerCase().includes(query)));
}

export function toggleDiscoverySelection(selection: Set<string>, result: ModelDiscoveryResponse | null, entry: ModelDiscoveryEntry, checked: boolean, settled = new Set<string>()): { selection: Set<string>; limit: boolean } {
  const next = new Set(selection);
  if (!checked) { next.delete(entry.id); return { selection: next, limit: false }; }
  if (!selectableDiscoveryEntry(result, entry, settled)) return { selection: next, limit: false };
  if (next.size >= MAX_DISCOVERY_SELECTION && !next.has(entry.id)) return { selection: next, limit: true };
  next.add(entry.id);
  return { selection: next, limit: false };
}

export function selectDiscoveryPage(selection: Set<string>, result: ModelDiscoveryResponse | null, page: ModelDiscoveryEntry[], settled = new Set<string>()) {
  const next = new Set(selection);
  for (const entry of page) if (selectableDiscoveryEntry(result, entry, settled)) next.add(entry.id);
  return next.size <= MAX_DISCOVERY_SELECTION ? { selection: next, limit: false } : { selection: new Set(selection), limit: true };
}

export function mergeImportResults(previous: ImportModelResult[], incoming: ImportModelResult[]): ImportModelResult[] {
  const byId = new Map(previous.map(item => [item.upstream_id, item]));
  for (const item of incoming) {
    const existing = byId.get(item.upstream_id);
    if (!existing || existing.status === "FAILED") byId.set(item.upstream_id, item);
  }
  return [...byId.values()];
}

export function settledImportIds(results: ImportModelResult[]): Set<string> {
  return new Set(results.filter(item => item.status !== "FAILED").map(item => item.upstream_id));
}

export function failedImportSelection(results: ImportModelResult[], result: ModelDiscoveryResponse | null, settled = new Set<string>()): Set<string> {
  const failed = new Set(results.filter(item => item.status === "FAILED").map(item => item.upstream_id));
  return new Set((result?.models ?? []).filter(entry => failed.has(entry.id) && selectableDiscoveryEntry(result, entry, settled)).map(entry => entry.id));
}

export function reconcileDiscoveryModels(result: ModelDiscoveryResponse, models: { id: number; revision: number; public_name: string; upstream_model_name: string | null }[]): ModelDiscoveryResponse {
  const upstream = new Map<string, { id: number; revision: number }>();
  const names = new Set<string>();
  for (const model of models) { names.add(model.public_name); if (model.upstream_model_name && !upstream.has(model.upstream_model_name)) upstream.set(model.upstream_model_name, model); }
  return { ...result, models: result.models.map(entry => {
    const saved = upstream.get(entry.id);
    return { ...entry, existing_model_id: saved?.id ?? null, existing_model_revision: saved?.revision ?? null, public_name_conflict: !saved && names.has(entry.id) };
  }) };
}

export function canAcceptDiscovery(serial: number, open: boolean, providerId: number | null, credential: string | null, ticket: { serial: number; providerId: number; credential: string | null }): boolean {
  return open && serial === ticket.serial && providerId === ticket.providerId && credential === ticket.credential;
}
