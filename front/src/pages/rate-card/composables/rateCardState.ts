import type {
  PreviewRateCardRequest,
  PricingPreviewResult,
  RateCardDetail,
  RateCardListPage,
  RateCardListQuery,
  RateCardSummary,
  ReplaceDraftPayload,
} from "../../../services/types/rateCards";
import {
  isAbortError,
  normalizeRateCardError,
  type RateCardClientError,
} from "./rateCardErrors.ts";

export interface RateCardStateApi {
  list(
    query: RateCardListQuery,
    signal?: AbortSignal,
  ): Promise<RateCardListPage>;
  detail(id: number, signal?: AbortSignal): Promise<RateCardDetail>;
  replaceDraft(
    id: number,
    payload: ReplaceDraftPayload,
  ): Promise<RateCardDetail>;
  preview(
    payload: PreviewRateCardRequest,
    signal?: AbortSignal,
  ): Promise<PricingPreviewResult>;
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
  saveLoading: boolean;
  mutationLoading: boolean;
  previewLoading: boolean;
  listError: RateCardClientError | null;
  detailError: RateCardClientError | null;
  saveError: RateCardClientError | null;
  mutationError: RateCardClientError | null;
  previewError: RateCardClientError | null;
  conflict: RateCardClientError | null;
  draftDirty: boolean;
}

export interface RateCardDetailMutationOptions {
  preserveDraftDirty?: boolean;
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
    saveLoading: false,
    mutationLoading: false,
    previewLoading: false,
    listError: null,
    detailError: null,
    saveError: null,
    mutationError: null,
    previewError: null,
    conflict: null,
    draftDirty: false,
  };
}

export function createRateCardStateController(
  api: RateCardStateApi,
  state: RateCardStoreState = createRateCardStoreState(),
) {
  let listSequence = 0;
  let detailSequence = 0;
  let saveSequence = 0;
  let mutationSequence = 0;
  let previewSequence = 0;
  let listController: AbortController | null = null;
  let detailController: AbortController | null = null;
  let previewController: AbortController | null = null;

  const loadList = async (
    nextFilters: Partial<RateCardListQuery> = {},
  ): Promise<RateCardListPage | null> => {
    state.filters = { ...state.filters, ...nextFilters };
    const query = { ...state.filters };
    listController?.abort();
    const controller = new AbortController();
    listController = controller;
    const sequence = ++listSequence;
    state.listLoading = true;
    state.listError = null;
    try {
      const page = await api.list(query, controller.signal);
      if (sequence !== listSequence) return null;
      state.items = page.items;
      state.total = page.total;
      state.filters = {
        ...state.filters,
        page: page.page,
        page_size: page.page_size,
      };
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
      state.draftDirty = false;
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

  const markDraftDirty = (dirty = true): void => {
    state.draftDirty = dirty;
  };

  const saveDraft = async (
    id: number,
    payload: ReplaceDraftPayload,
  ): Promise<RateCardDetail | null> => {
    const sequence = ++saveSequence;
    state.saveLoading = true;
    state.saveError = null;
    state.conflict = null;
    try {
      const detail = await api.replaceDraft(id, payload);
      if (sequence !== saveSequence || state.detailId !== id) return null;
      state.detail = detail;
      state.draftDirty = false;
      return detail;
    } catch (error) {
      if (sequence !== saveSequence) return null;
      const normalized = normalizeRateCardError(error);
      state.saveError = normalized;
      if (normalized.conflict) state.conflict = normalized;
      throw normalized;
    } finally {
      if (sequence === saveSequence) state.saveLoading = false;
    }
  };

  const runDetailMutation = async (
    operation: () => Promise<RateCardDetail>,
    options: RateCardDetailMutationOptions = {},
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
      if (!options.preserveDraftDirty) state.draftDirty = false;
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
    listSequence += 1;
    detailSequence += 1;
    saveSequence += 1;
    mutationSequence += 1;
    previewSequence += 1;
    state.listLoading = false;
    state.detailLoading = false;
    state.saveLoading = false;
    state.mutationLoading = false;
    state.previewLoading = false;
  };

  return {
    state,
    loadList,
    loadDetail,
    markDraftDirty,
    saveDraft,
    runDetailMutation,
    runPreview,
    cancelPreview,
    clearConflict,
    stop,
  };
}
