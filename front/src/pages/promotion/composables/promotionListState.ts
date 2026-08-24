import type {
  PromotionListPage,
  PromotionListQuery,
  PromotionPhase,
  PromotionScope,
} from "@/services/types";
import { isPromotionAbort, normalizePromotionError } from "./promotionErrors.ts";

export type PromotionRouteQueryValue = string | string[] | null | undefined;
export type PromotionRouteQuery = Record<string, PromotionRouteQueryValue>;

const SCOPES = new Set<PromotionScope>(["PROVIDER", "MODEL"]);
const PHASES = new Set<PromotionPhase>([
  "FUTURE",
  "CURRENT",
  "HISTORICAL",
  "CANCELLED",
]);

function first(value: PromotionRouteQueryValue): string | undefined {
  return Array.isArray(value) ? value[0] : value ?? undefined;
}

function positiveInteger(value: string | undefined): number | undefined {
  if (!value || !/^\d+$/.test(value)) return undefined;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : undefined;
}

function nonNegativeInteger(value: string | undefined): number | undefined {
  if (!value || !/^\d+$/.test(value)) return undefined;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed >= 0 ? parsed : undefined;
}

export function parsePromotionRouteQuery(
  query: PromotionRouteQuery,
): PromotionListQuery {
  const scope = first(query.scope);
  const phase = first(query.phase);
  const pageSize = positiveInteger(first(query.page_size));
  const targetId = positiveInteger(first(query.target_id));
  return {
    ...(scope && SCOPES.has(scope as PromotionScope)
      ? { scope: scope as PromotionScope }
      : {}),
    ...(scope && SCOPES.has(scope as PromotionScope) && targetId
      ? { target_id: targetId }
      : {}),
    ...(phase && PHASES.has(phase as PromotionPhase)
      ? { phase: phase as PromotionPhase }
      : {}),
    ...(nonNegativeInteger(first(query.active_at)) !== undefined
      ? { active_at: nonNegativeInteger(first(query.active_at)) }
      : {}),
    page: positiveInteger(first(query.page)) ?? 1,
    page_size: pageSize && pageSize <= 100 ? pageSize : 20,
  };
}

export function buildPromotionRouteQuery(
  filters: PromotionListQuery,
): PromotionRouteQuery {
  return {
    ...(filters.scope ? { scope: filters.scope } : {}),
    ...(filters.scope && filters.target_id
      ? { target_id: String(filters.target_id) }
      : {}),
    ...(filters.phase ? { phase: filters.phase } : {}),
    ...(filters.active_at !== undefined
      ? { active_at: String(filters.active_at) }
      : {}),
    page: String(filters.page ?? 1),
    page_size: String(filters.page_size ?? 20),
  };
}

export interface PromotionListState {
  loading: boolean;
  error: string | null;
  items: PromotionListPage["items"];
  total: number;
  filters: PromotionListQuery;
}

export const createPromotionListState = (): PromotionListState => ({
  loading: false,
  error: null,
  items: [],
  total: 0,
  filters: { page: 1, page_size: 20 },
});

export interface PromotionListApi {
  list: (
    query: PromotionListQuery,
    signal?: AbortSignal,
  ) => Promise<PromotionListPage>;
}

export function createPromotionListController(
  api: PromotionListApi,
  state: PromotionListState,
) {
  let generation = 0;
  let controller: AbortController | null = null;

  const load = async (filters: PromotionListQuery) => {
    const current = ++generation;
    controller?.abort();
    controller = new AbortController();
    state.loading = true;
    state.error = null;
    state.filters = { ...filters };
    try {
      const page = await api.list(filters, controller.signal);
      if (current !== generation) return null;
      state.items = page.items;
      state.total = page.total;
      return page;
    } catch (error) {
      if (current !== generation || isPromotionAbort(error)) return null;
      state.error = normalizePromotionError(error).message;
      return null;
    } finally {
      if (current === generation) state.loading = false;
    }
  };

  const stop = () => {
    generation += 1;
    controller?.abort();
    controller = null;
    state.loading = false;
  };

  return { load, stop };
}
