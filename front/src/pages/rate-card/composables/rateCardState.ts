import type {
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
} from "../../../services/types/index";

export interface RateCardServicePort {
  list(
    query: RateCardListQuery,
    signal?: AbortSignal,
  ): Promise<RateCardListPage>;
  detail(id: number, signal?: AbortSignal): Promise<RateCardDetail>;
}

export interface RateCardStoreState {
  filters: RateCardListQuery;
  items: RateCardDetail[];
  listLoading: boolean;
  listError: Error | null;
  detail: RateCardDetail | null;
  detailLoading: boolean;
  detailError: Error | null;
  mutationLoading: boolean;
  mutationError: Error | null;
  hasUnsavedChanges: boolean;
}

const errorValue = (error: unknown): Error =>
  error instanceof Error ? error : new Error(String(error));

export function createRateCardStoreState(): RateCardStoreState {
  return {
    filters: {},
    items: [],
    listLoading: false,
    listError: null,
    detail: null,
    detailLoading: false,
    detailError: null,
    mutationLoading: false,
    mutationError: null,
    hasUnsavedChanges: false,
  };
}

export function createRateCardStateController(
  service: RateCardServicePort,
  state: RateCardStoreState,
) {
  let listAbort: AbortController | null = null;
  let detailAbort: AbortController | null = null;

  const loadList = async (
    filters: RateCardListQuery = {},
  ): Promise<RateCardListPage | null> => {
    listAbort?.abort();
    const controller = new AbortController();
    listAbort = controller;
    state.filters = { ...filters };
    state.listLoading = true;
    state.listError = null;
    try {
      const page = await service.list(filters, controller.signal);
      if (controller.signal.aborted) return null;
      state.items = page;
      return page;
    } catch (error) {
      if (!controller.signal.aborted) state.listError = errorValue(error);
      return null;
    } finally {
      if (!controller.signal.aborted) state.listLoading = false;
    }
  };

  const loadDetail = async (id: number): Promise<RateCardDetail | null> => {
    detailAbort?.abort();
    const controller = new AbortController();
    detailAbort = controller;
    state.detailLoading = true;
    state.detailError = null;
    try {
      const detail = await service.detail(id, controller.signal);
      if (controller.signal.aborted) return null;
      state.detail = detail;
      return detail;
    } catch (error) {
      if (!controller.signal.aborted) state.detailError = errorValue(error);
      return null;
    } finally {
      if (!controller.signal.aborted) state.detailLoading = false;
    }
  };

  const runDetailMutation = async (
    operation: () => Promise<RateCardDetail>,
  ): Promise<RateCardDetail | null> => {
    if (state.mutationLoading) return null;
    state.mutationLoading = true;
    state.mutationError = null;
    try {
      const detail = await operation();
      state.detail = detail;
      return detail;
    } catch (error) {
      state.mutationError = errorValue(error);
      throw error;
    } finally {
      state.mutationLoading = false;
    }
  };

  const stop = (): void => {
    listAbort?.abort();
    detailAbort?.abort();
  };
  return {
    loadList,
    loadDetail,
    runDetailMutation,
    stop,
    markUnsavedChanges(value: boolean) {
      state.hasUnsavedChanges = value;
    },
  };
}
