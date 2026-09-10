import type {
  PreviewRateCardRequest,
  PricingPreviewResult,
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
  RateCardSummary,
} from "../../../services/types/rateCards";
import {
  isAbortError,
  normalizeRateCardError,
  type RateCardClientError,
} from "./rateCardErrors.ts";

export interface RateCardStateApi {
  list(query: RateCardListQuery, signal?: AbortSignal): Promise<RateCardListPage>;
  detail(id: number, signal?: AbortSignal): Promise<RateCardDetail>;
  preview(payload: PreviewRateCardRequest, signal?: AbortSignal): Promise<PricingPreviewResult>;
}

export interface RateCardStoreState {
  filters: RateCardListQuery;
  items: RateCardSummary[];
  total: number;
  detail: RateCardDetail | null;
  detailId: number | null;
  preview: PricingPreviewResult | null;
  listLoading: boolean;
  detailLoading: boolean;
  mutationLoading: boolean;
  previewLoading: boolean;
  listError: RateCardClientError | null;
  detailError: RateCardClientError | null;
  mutationError: RateCardClientError | null;
  previewError: RateCardClientError | null;
  conflict: RateCardClientError | null;
  unsavedChanges: boolean;
}

export function createRateCardStoreState(): RateCardStoreState {
  return {
    filters: { page: 1, page_size: 20 },
    items: [],
    total: 0,
    detail: null,
    detailId: null,
    preview: null,
    listLoading: false,
    detailLoading: false,
    mutationLoading: false,
    previewLoading: false,
    listError: null,
    detailError: null,
    mutationError: null,
    previewError: null,
    conflict: null,
    unsavedChanges: false,
  };
}

export function createRateCardStateController(
  api: RateCardStateApi,
  state: RateCardStoreState = createRateCardStoreState(),
) {
  let listSequence = 0;
  let detailSequence = 0;
  let mutationSequence = 0;
  let previewSequence = 0;
  let listController: AbortController | null = null;
  let detailController: AbortController | null = null;
  let previewController: AbortController | null = null;

  const loadList = async (
    nextFilters: Partial<RateCardListQuery> = {},
  ): Promise<RateCardListPage | null> => {
    state.filters = { ...state.filters, ...nextFilters };
    listController?.abort();
    const controller = new AbortController();
    listController = controller;
    const sequence = ++listSequence;
    state.listLoading = true;
    state.listError = null;
    try {
      const page = await api.list({ ...state.filters }, controller.signal);
      if (sequence !== listSequence) return null;
      state.items = page.items;
      state.total = page.total;
      state.filters = { ...state.filters, page: page.page, page_size: page.page_size };
      return page;
    } catch (error) {
      if (sequence !== listSequence || isAbortError(error)) return null;
      const normalized = normalizeRateCardError(error);
      state.listError = normalized;
      throw normalized;
    } finally {
      if (sequence === listSequence) state.listLoading = false;
    }
  };

  const loadDetail = async (id: number): Promise<RateCardDetail | null> => {
    detailController?.abort();
    const controller = new AbortController();
    detailController = controller;
    const sequence = ++detailSequence;
    state.detailId = id;
    state.detailLoading = true;
    state.detailError = null;
    try {
      const detail = await api.detail(id, controller.signal);
      if (sequence !== detailSequence || state.detailId !== id) return null;
      state.detail = detail;
      state.unsavedChanges = false;
      state.conflict = null;
      return detail;
    } catch (error) {
      if (sequence !== detailSequence || isAbortError(error)) return null;
      const normalized = normalizeRateCardError(error);
      state.detailError = normalized;
      throw normalized;
    } finally {
      if (sequence === detailSequence) state.detailLoading = false;
    }
  };

  const markUnsavedChanges = (dirty = true): void => {
    state.unsavedChanges = dirty;
  };

  const runDetailMutation = async (
    operation: () => Promise<RateCardDetail>,
  ): Promise<RateCardDetail | null> => {
    const sequence = ++mutationSequence;
    state.mutationLoading = true;
    state.mutationError = null;
    state.conflict = null;
    try {
      const detail = await operation();
      if (sequence !== mutationSequence) return null;
      state.detail = detail;
      state.detailId = detail.id;
      state.unsavedChanges = false;
      return detail;
    } catch (error) {
      if (sequence !== mutationSequence) return null;
      const normalized = normalizeRateCardError(error);
      state.mutationError = normalized;
      if (normalized.conflict) state.conflict = normalized;
      throw normalized;
    } finally {
      if (sequence === mutationSequence) state.mutationLoading = false;
    }
  };

  const runPreview = async (
    payload: PreviewRateCardRequest,
  ): Promise<PricingPreviewResult | null> => {
    previewController?.abort();
    const controller = new AbortController();
    previewController = controller;
    const sequence = ++previewSequence;
    state.previewLoading = true;
    state.previewError = null;
    try {
      const result = await api.preview(payload, controller.signal);
      if (sequence !== previewSequence) return null;
      state.preview = result;
      return result;
    } catch (error) {
      if (sequence !== previewSequence || isAbortError(error)) return null;
      const normalized = normalizeRateCardError(error, "Rate Card preview failed");
      state.previewError = normalized;
      throw normalized;
    } finally {
      if (sequence === previewSequence) state.previewLoading = false;
    }
  };

  const cancelPreview = (): void => {
    previewController?.abort();
    previewController = null;
    previewSequence += 1;
    state.previewLoading = false;
  };

  const clearConflict = (): void => {
    state.conflict = null;
  };

  const stop = (): void => {
    listController?.abort();
    detailController?.abort();
    previewController?.abort();
  };

  return {
    state,
    loadList,
    loadDetail,
    markUnsavedChanges,
    runDetailMutation,
    runPreview,
    cancelPreview,
    clearConflict,
    stop,
  };
}
