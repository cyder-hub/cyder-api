import type {
  BindingExpectation,
  ModelKind,
  ModelRateCardSummary,
  QuickCreateModelRateCardPayload,
  RateCardListPage,
  RateCardSummary,
} from "../../../services/types/index";
import { parsePicoAmount } from "../../rate-card/composables/rateCardNumbers.ts";

export function expectedModelRateCardBinding(
  rateCard: ModelRateCardSummary | null,
): BindingExpectation {
  return rateCard
    ? { kind: "BOUND", revision: rateCard.binding_revision }
    : { kind: "UNBOUND" };
}

export function preferredModelCopyVersionId(
  rateCard: ModelRateCardSummary | null,
): number | null {
  return rateCard?.current_version?.id ?? rateCard?.next_future_version?.id ?? null;
}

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

export interface QuickRateCardForm {
  name: string;
  description: string;
  currency: "CNY" | "USD";
  uncachedInput: string;
  output: string;
  cacheWrite: string;
  cacheRead: string;
}

export function createQuickRateCardForm(modelName = ""): QuickRateCardForm {
  return {
    name: modelName ? `${modelName} pricing` : "",
    description: "",
    currency: "USD",
    uncachedInput: "",
    output: "",
    cacheWrite: "",
    cacheRead: "",
  };
}

export type BuildQuickRateCardResult =
  | { ok: true; payload: QuickCreateModelRateCardPayload }
  | { ok: false; field: keyof QuickRateCardForm; message: string };

export function buildQuickRateCardPayload(
  form: QuickRateCardForm,
  expectedBinding: BindingExpectation,
): BuildQuickRateCardResult {
  const name = form.name.trim();
  if (!name) return { ok: false, field: "name", message: "Name is required" };
  if ([...name].length > 120) {
    return { ok: false, field: "name", message: "Name must contain at most 120 characters" };
  }
  if ([...form.description].length > 1_000) {
    return {
      ok: false,
      field: "description",
      message: "Description must contain at most 1000 characters",
    };
  }
  const parseRequired = (
    field: "uncachedInput" | "output",
  ): { ok: true; value: number } | { ok: false; field: typeof field; message: string } => {
    if (!form[field].trim()) return { ok: false, field, message: "Amount is required" };
    try {
      return { ok: true, value: parsePicoAmount(form[field]) };
    } catch (error) {
      return { ok: false, field, message: error instanceof Error ? error.message : String(error) };
    }
  };
  const parseOptional = (
    field: "cacheWrite" | "cacheRead",
  ): { ok: true; value: number | null } | { ok: false; field: typeof field; message: string } => {
    if (!form[field].trim()) return { ok: true, value: null };
    try {
      return { ok: true, value: parsePicoAmount(form[field]) };
    } catch (error) {
      return { ok: false, field, message: error instanceof Error ? error.message : String(error) };
    }
  };
  const input = parseRequired("uncachedInput");
  if (!input.ok) return input;
  const output = parseRequired("output");
  if (!output.ok) return output;
  const cacheWrite = parseOptional("cacheWrite");
  if (!cacheWrite.ok) return cacheWrite;
  const cacheRead = parseOptional("cacheRead");
  if (!cacheRead.ok) return cacheRead;
  return {
    ok: true,
    payload: {
      expected_binding: expectedBinding,
      name,
      description: form.description.trim() || null,
      currency_code: form.currency,
      uncached_input_amount_picos: input.value,
      output_amount_picos: output.value,
      cache_write_amount_picos: cacheWrite.value,
      cache_read_amount_picos: cacheRead.value,
    },
  };
}
