import type { ModelRateCardSummary } from "../../../services/types/index";

export type ModelRateCardDisplayState =
  | "UNBOUND"
  | "CURRENT"
  | "FUTURE_ONLY"
  | "NO_EFFECTIVE_VERSION"
  | "ARCHIVED_BOUND";

export function modelRateCardDisplayState(
  rateCard: ModelRateCardSummary | null,
): ModelRateCardDisplayState {
  if (!rateCard) return "UNBOUND";
  if (rateCard.state === "ARCHIVED") return "ARCHIVED_BOUND";
  if (rateCard.current_version) return "CURRENT";
  if (rateCard.next_future_version) return "FUTURE_ONLY";
  return "NO_EFFECTIVE_VERSION";
}
