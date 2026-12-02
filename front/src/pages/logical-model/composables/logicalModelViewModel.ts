import type { LogicalModelDetail, ModelSummaryItem } from "@/services/types";

export function buildLogicalTargetGroups(models: ModelSummaryItem[], search = "") {
  const terms = search.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const groups = new Map<number, { providerId: number; providerName: string; models: ModelSummaryItem[] }>();
  for (const model of models) {
    const text = `${model.provider_name} ${model.public_name} ${model.upstream_model_name}`.toLowerCase();
    if (!terms.every(term => text.includes(term))) continue;
    let group = groups.get(model.provider_id);
    if (!group) {
      group = { providerId: model.provider_id, providerName: model.provider_name, models: [] };
      groups.set(model.provider_id, group);
    }
    group.models.push(model);
  }
  return [...groups.values()];
}

export interface LogicalModelPageState {
  items: LogicalModelDetail[];
  isPageEmpty: boolean;
  isSearchEmpty: boolean;
}

export function buildLogicalModelPageState(
  items: LogicalModelDetail[],
  query: string,
): LogicalModelPageState {
  const hasQuery = query.trim().length > 0;
  return {
    items,
    isPageEmpty: !hasQuery && items.length === 0,
    isSearchEmpty: hasQuery && items.length === 0,
  };
}
