import type { CostAnalysisFilter, ModelKind } from "@/services/types";
import {
  buildCostRouteQuery,
  parseCostRouteState,
  resolveBrowserCostTimezone,
} from "./useCostRouteState.ts";

export const COST_RECORD_RETURN_STATE = "requestRecordDrawerFromCost";

export function buildCostContextLocation(
  filters: CostAnalysisFilter,
  now = Date.now(),
  browserTimezone = resolveBrowserCostTimezone(),
) {
  const state = parseCostRouteState({}, now, browserTimezone).state;
  return {
    name: "Cost",
    query: buildCostRouteQuery({ ...state, filters }),
  };
}

export function buildRateCardCostLocation(
  modelKind: ModelKind,
  currencyCode: string,
  now = Date.now(),
  browserTimezone = resolveBrowserCostTimezone(),
) {
  return buildCostContextLocation(
    { model_kind: modelKind, currency_code: currencyCode.trim().toUpperCase() },
    now,
    browserTimezone,
  );
}

export function costSourceAnchor(sourceId: number): string {
  return `cost-source-${sourceId}`;
}

export function buildProviderSourceLocation(
  providerId: number,
  sourceId: number,
) {
  return {
    name: "ProviderEdit",
    params: { id: providerId },
    query: { tab: "sources" },
    hash: `#${costSourceAnchor(sourceId)}`,
  };
}

export function buildRecordCostLocation(requestId: string) {
  return {
    name: "Record",
    query: { request_id: requestId, record_tab: "cost" },
    state: { [COST_RECORD_RETURN_STATE]: true },
  };
}
