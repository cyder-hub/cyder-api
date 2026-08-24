import type { EffectivePromotion, EffectivePromotionQuery } from "@/services/types";
import { isPromotionAbort, normalizePromotionError } from "./promotionErrors.ts";

export interface EffectivePromotionState {
  loading: boolean;
  error: string | null;
  result: EffectivePromotion | null;
}

export const createEffectivePromotionState = (): EffectivePromotionState => ({
  loading: false,
  error: null,
  result: null,
});

export function createEffectivePromotionController(
  preview: (
    query: EffectivePromotionQuery,
    signal?: AbortSignal,
  ) => Promise<EffectivePromotion>,
  state: EffectivePromotionState,
) {
  let generation = 0;
  let controller: AbortController | null = null;

  const load = async (query: EffectivePromotionQuery) => {
    const current = ++generation;
    controller?.abort();
    controller = new AbortController();
    state.loading = true;
    state.error = null;
    state.result = null;
    try {
      const result = await preview(query, controller.signal);
      if (current !== generation) return null;
      state.result = result;
      return result;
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
