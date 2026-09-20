import type { ModelSummaryItem } from "@/services/types";
import type { ModelPageState } from "../types";

const sortModelSummaries = (models: ModelSummaryItem[]) =>
  [...models].sort((left, right) => {
    return (
      left.provider_name.localeCompare(right.provider_name) ||
      left.public_name.localeCompare(right.public_name)
    );
  });

export const buildModelPageState = (
  models: ModelSummaryItem[],
  query: string,
): ModelPageState => {
  const normalizedQuery = query.trim().toLowerCase();
  const sortedItems = sortModelSummaries(models);
  const filteredItems = !normalizedQuery
    ? sortedItems
    : sortedItems.filter((item) => {
        const haystack = [
          item.provider_name,
          item.provider_key,
        item.public_name,
        item.upstream_model_name,
        ...(item.capabilities ?? []),
        ...(item.channel_operations ?? []).map((entry) => entry.operation),
        ]
          .join(" ")
          .toLowerCase();
        return haystack.includes(normalizedQuery);
      });

  return {
    filteredItems,
    isPageEmpty: models.length === 0,
    isSearchEmpty: models.length > 0 && filteredItems.length === 0,
  };
};
