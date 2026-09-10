import type {
  ModelKind,
  RateCardListPage,
  RateCardSummary,
} from "../../../services/types/index";

export interface ModelRateCardSearchState {
  query: string;
  items: RateCardSummary[];
  loading: boolean;
  error: string | null;
}

export function createModelRateCardSearchState(): ModelRateCardSearchState {
  return { query: "", items: [], loading: false, error: null };
}

export function createCompatibleRateCardSearchController(
  list: (
    query: {
      name?: string;
      model_kind: ModelKind;
      state: "ACTIVE";
      page: number;
      page_size: number;
    },
    signal?: AbortSignal,
  ) => Promise<RateCardListPage>,
  modelKind: () => ModelKind,
  state: ModelRateCardSearchState,
  debounceMs = 300,
) {
  let sequence = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let abortController: AbortController | null = null;

  const run = async (rawQuery = state.query): Promise<RateCardSummary[] | null> => {
    state.query = rawQuery;
    abortController?.abort();
    const controller = new AbortController();
    abortController = controller;
    const currentSequence = ++sequence;
    state.loading = true;
    state.error = null;
    try {
      const name = rawQuery.trim();
      const page = await list(
        {
          ...(name ? { name } : {}),
          model_kind: modelKind(),
          state: "ACTIVE",
          page: 1,
          page_size: 20,
        },
        controller.signal,
      );
      if (currentSequence !== sequence) return null;
      state.items = page.items;
      return page.items;
    } catch (error) {
      if (currentSequence !== sequence || controller.signal.aborted) return null;
      state.error = error instanceof Error ? error.message : String(error);
      return null;
    } finally {
      if (currentSequence === sequence) state.loading = false;
    }
  };

  const schedule = (query: string): void => {
    state.query = query;
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      timer = null;
      void run(query);
    }, debounceMs);
  };

  const stop = (): void => {
    if (timer) clearTimeout(timer);
    timer = null;
    abortController?.abort();
    abortController = null;
    sequence += 1;
    state.loading = false;
  };

  return { run, schedule, stop };
}
