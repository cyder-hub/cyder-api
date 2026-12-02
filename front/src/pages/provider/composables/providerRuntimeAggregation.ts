import type {
  ProviderRuntimeItem,
  ProviderRuntimeLevel,
} from "@/services/types";
import type { ProviderRuntimeLevelMap } from "../types";

const runtimeLevelPriority: Record<ProviderRuntimeLevel, number> = {
  degraded: 3,
  healthy: 2,
  no_traffic: 1,
};

export function aggregateProviderRuntimeLevels(
  runtimeItems: ProviderRuntimeItem[],
): ProviderRuntimeLevelMap {
  return runtimeItems.reduce<ProviderRuntimeLevelMap>((levels, item) => {
    const runtimeLevel: ProviderRuntimeLevel =
      item.error_count > 0
        ? "degraded"
        : item.request_count > 0
          ? "healthy"
          : "no_traffic";
    const current = levels[item.provider_id];
    if (
      current === undefined ||
      runtimeLevelPriority[runtimeLevel] > runtimeLevelPriority[current]
    ) {
      levels[item.provider_id] = runtimeLevel;
    }
    return levels;
  }, {});
}
