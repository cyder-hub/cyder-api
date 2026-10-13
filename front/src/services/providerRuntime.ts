import { request } from "./http";
import { buildProviderRuntimeSnapshotQuery } from "./query";
import type {
  ProviderRuntimeListParams,
  ProviderRuntimeSnapshot,
} from "./types";

export function getProviderRuntimeSnapshot(
  params: ProviderRuntimeListParams = {},
  signal?: AbortSignal,
  parent?: string,
): Promise<ProviderRuntimeSnapshot> {
  const qs = buildProviderRuntimeSnapshotQuery(params);
  return request.get(
    `/api/admin/provider/runtime/snapshot${qs ? `?${qs}` : ""}`,
    { signal, _cyderPerformanceParent:parent },
  );
}
